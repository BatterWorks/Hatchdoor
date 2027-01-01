import { createPortal } from "react-dom";
import {
  Component,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type Ref,
  type RefObject,
} from "react";

import ReactMarkdown from "react-markdown";
import { Link, useLocation, useNavigate, useParams } from "react-router-dom";
import { apiFetch, onSignedInAgain } from "../api/api";
import { asReadFailure, readJson, type ReadFailure } from "../api/apiError";
import rehypeKatex from "rehype-katex";

import {
  failedOnMissingFolder,
  folderMayHaveGone,
  noteInSyncConflict,
  readFailureSentence,
  vaultBehindFailure,
} from "../app/vaultSlotLogic";
import { DEFAULT_NOTE_WIDTH, type NoteWidth } from "../features/settings";
import { lastSignedInAs } from "../features/signing-in";
import { isSomeoneElseSignedIn } from "../lib/appPerson";
import { parseFrontmatter, stripVaultNoteLinks } from "../lib/markdown";
import {
  duplicateTitleHeadingLine,
  extractMarkdownHeadings,
  slugifyHeading,
  type NoteHeading,
} from "../lib/noteHeadings";
import { NOTE_SYNTAX_PLUGINS } from "../lib/markdownSyntax";
import { hideComments } from "../lib/noteComments";
import { detectLineEnding, frontmatterLineOffset } from "../lib/sourceMap";
import { LINK_CHECK_FAILED } from "../hooks/useCreateFromLink";
import { useIsMobile } from "../hooks/useIsMobile";
import type { NoteMovedHere } from "../hooks/useNoteActions";
import {
  noteSaves,
  useNoteAutosave,
  type SaveOutcome,
} from "../hooks/useNoteAutosave";
import { useRunningSave } from "../hooks/useRunningSave";
import { holdAppReload } from "../lib/reloadGuard";
import { safeGetItem, safeSetItem } from "../lib/storage";
import {
  createSearchHighlightPlugin,
  normalizeSearchQuery,
  setActiveSearchHit as setActiveSearchHitClass,
} from "../lib/noteSearch";
import { isNoteEqual, isNoteLinksEqual } from "../lib/stateCompare";
import type {
  ActiveNoteMeta,
  ExplorerNote,
  Note,
  NoteLinks,
  VaultId,
  VaultQualifiedLinks,
  VaultQualifiedNote,
  VaultSummary,
} from "../types";
import {
  describeWriteOutcome,
  getWriteCapabilities,
  isConflictError,
  isNoteMovedError,
  savingEndedBy,
  type SavingEnded,
  isVaultNotFoundError,
  isRefusedWrite,
  NOTE_NOT_FOUND_CODE,
  VAULT_NOT_FOUND_CODE,
  saveNoteText,
  uploadAttachment,
  vaultNoteUrl,
} from "../api/writeApi";
import {
  clearNoteDraft,
  dropMovedCopy,
  guardDraft,
  holdNoteDraft,
  isSameCopy,
  isSameText,
  listHeldDrafts,
  loadNoteDraft,
  newDraftWriter,
  noteDraftKey,
  onDraftHeld,
  saveNoteDraft,
  type DraftWriter,
  type NoteDraft,
} from "../lib/writeDrafts";
import { NoteEditor, type UploadedAttachment } from "./NoteEditor";
import type { NoteCandidate } from "../lib/noteCandidates";
import { recheckVault, refreshVaultCollection } from "../vaults";
import { linkStyleOf, noteLinkText } from "./note-page/linkStyle";
import { LeaveDialog, LeaveGuard } from "../app/LeaveGuard";
import { NoteSkeleton, StateBlock, StatusBadge, UiButton } from "./ui";
import { SaveState } from "./note-page/SaveState";
import {
  attachmentEmbedText,
  uploadNoteAttachment,
  type NoteAttachmentUpload,
} from "./note-page/attachmentDrop";
import {
  jumpToHeading,
  scrollElementIntoView,
  useCurrentHeading,
} from "./note-page/dom";
import {
  LiveEditor,
  type LiveEditorHandle,
} from "./note-page/live-editor/LiveEditor";
import type { EditorPlace } from "./note-page/live-editor/place";
import {
  createNoteLinkResolver,
  wikilinkLabel,
} from "./note-page/live-editor/noteLinks";
import { NotePreview } from "./note-page/NotePreview";
import { NoteEmbedContext } from "./note-page/noteEmbeds";
import { MissingLinkContext, type NoteLinkRef } from "./note-page/missingLinks";
import {
  createNoteMarkdownComponents,
  noteUrlTransform,
} from "./note-page/renderers";
import { SavedQueryProvider } from "./note-page/SavedQueryBlock";
import {
  remarkHideQueryMarkers,
  useSavedQueries,
} from "./note-page/savedQueries";
import {
  NoteLinksPanel,
  NoteProperties,
  NoteTocDesktop,
  NoteTocMobile,
  SearchHitNavigator,
} from "./note-page/sections";
import {
  cachedAssetHref,
  findLinkedNote,
  findNoteAtPath,
  isKnownMissing,
  noteLinkAnchor,
  resolveAssetTargets,
  resolveNoteTargets,
  ResolvedAssetsContext,
  useResolvedWikilinks,
} from "./note-page/wikilinks";
import { readNoteSpans } from "./note-page/noteTree";

/** The browser remembers whether notes open rendered or in the editor. */
const READING_VIEW_KEY = "hatchdoor.noteReadingView";

/**
 * Trailing debounce on the localStorage draft write (#330). A draft written per
 * keystroke costs a full `JSON.stringify` of the note plus a synchronous
 * `setItem`, which on WebKit is a cross-process call and lands on the typing
 * path of a long note. One write per pause is enough: the page also writes
 * synchronously on the way out, which is the moment the draft exists for.
 */
const DRAFT_WRITE_DEBOUNCE_MS = 700;

/** A note's text at one version. The hash is missing when a save's answer
 * named none. */
type HeldText = { content: string; hash: string | null | undefined };

/** Whether what the vault is known to hold is this text. */
const vaultHeld = (known: HeldText | null, text: string) =>
  known !== null && isSameText(text, known.content);

/** What the vault holds once an earlier visit's save is answered, given what
 * this visit read before that: the text saved, or the read when it shows a
 * version that came after it. Null when nobody can say (#1006). */
function heldAfterSave(
  ended: SaveOutcome | null | undefined,
  read: Note,
): HeldText | null {
  if (!ended?.ok || ended.newerUnanswered) {
    return null;
  }
  const hash = ended.result.content_hash;
  return read.content_hash === hash ||
    !ended.wroteOver.includes(read.content_hash)
    ? { content: read.content, hash: read.content_hash }
    : { content: ended.content, hash };
}

/** The note as read, beside the text the page holds of it. Of a version the
 * page is not based on, it takes only what the note is called by. */
function besideOwnText(held: Note, read: Note): Note {
  const beside =
    read.content_hash === held.content_hash
      ? { ...read, content: held.content }
      : { ...held, slug: read.slug, relative_path: read.relative_path };
  return isNoteEqual(held, beside) ? held : beside;
}

/** The stored draft at a path, if it still is the copy `own`. */
function storedCopyOf(
  own: NoteDraft | null | undefined,
  vaultId: string,
  relativePath: string,
): NoteDraft | null {
  const stored = loadNoteDraft(vaultId, relativePath);
  return isSameCopy(stored, own) ? stored : null;
}

/**
 * Browsers cap the total body of in-flight `keepalive` requests at 64KB and
 * reject anything over it outright, so a long note cannot leave by that door.
 * The margin covers the JSON envelope and the expected-hash field; above the
 * limit the save goes out as an ordinary request and the synchronous draft is
 * what actually survives the page.
 */
const KEEPALIVE_BODY_LIMIT_BYTES = 60_000;

/** What the server said is at the opened note's path once its slug named
 * another file (#627), or none (#974). */
type MovedLookup =
  | { kind: "pending" }
  | { kind: "taken"; slug: string }
  | { kind: "gone" }
  | { kind: "unknown" };

/** Which note a scheduled draft write belongs to, and the version it is an
 * edit of. Captured when the write is scheduled, so a pending write cannot
 * follow the page onto the next note. */
type DraftTarget = {
  vaultId: string;
  /** The note's Vault-relative path, its identity (#627): its slug can move
   * to a same-named note while it is open. */
  relativePath: string;
  baseContentHash: string;
  /** The visit that typed it. */
  writer: DraftWriter;
};

/**
 * Whether the primary pointer cannot hover, which is what puts the editor's
 * formatting in a bar above the keyboard rather than in a floating toolbar
 * (#540). Guarded because jsdom and older WebKit do not implement matchMedia.
 */
function isCoarsePointer(): boolean {
  return window.matchMedia?.("(pointer: coarse)").matches ?? false;
}

// Said only while a draft is kept.
const KEPT_HERE = " Your text is kept in this browser.";
const KEPT_FOR_SETTINGS = `${KEPT_HERE} Once you leave this page, find it in Settings, under Unsaved drafts.`;

const OLDER_EDIT_HELD =
  "An unsaved edit to this note is being held, but the note has changed since. Use Source to review it against the current version.";

const SOURCE_UNSAVED_MESSAGE =
  "This note has text in Source that is not saved yet.";

/** The folder a note sits in, with " / " between its parts; empty at a
 * Vault's top. */
function noteFolderOf(relativePath: string): string {
  const parts = relativePath.split("/");
  parts.pop();
  return parts.join(" / ");
}

/** How long after each failed save the page sends the edit again by itself. */
const AUTOSAVE_RETRY_DELAYS_MS = [5_000, 15_000, 30_000, 60_000, 60_000];

/**
 * The line of the note body the Source editor's caret is on, or null when it
 * is near the top, where there is no place to keep. The Source field holds
 * either the whole file or the body alone (when the frontmatter is shown as
 * fields above it), and the two are told apart by length.
 */
function sourceCaretBodyLine(content: string): number | null {
  const field = document.querySelector<HTMLTextAreaElement>(
    ".note-editor-textarea",
  );
  if (!field) {
    return null;
  }
  const fieldLine = field.value
    .slice(0, field.selectionStart)
    .split("\n").length;
  const wholeFile = field.value.length >= content.length;
  const line = wholeFile
    ? fieldLine - frontmatterLineOffset(content)
    : fieldLine;
  return line > 12 ? line - 3 : null;
}

/**
 * The note split into the lines before the body (the frontmatter block, when
 * there is one) and the body with `\n` endings, which is what the editor
 * holds. `compose` puts an edited body back under the current frontmatter in
 * the file's own line ending, so a CRLF note stays CRLF (ADR-22).
 */
function splitBody(content: string): { body: string; offset: number } {
  const offset = frontmatterLineOffset(content);
  return {
    body: content.split(/\r?\n/).slice(offset).join("\n"),
    offset,
  };
}

function composeContent(current: string, body: string): string {
  const ending = detectLineEnding(current);
  const head = current.split(/\r?\n/).slice(0, frontmatterLineOffset(current));
  return [...head, ...body.split("\n")].join(ending);
}

/** Flattens the wire response's per-link `vault_id` (always the note's own —
 * cross-Vault backlinks are ruled out by #62) into the simpler local shape
 * the rest of this page and `stateCompare` already work with. */
function unwrapLinks(wire: VaultQualifiedLinks): NoteLinks {
  return {
    outgoing: wire.outgoing.map((entry) => entry.link),
    backlinks: wire.backlinks.map((entry) => entry.link),
  };
}

const NOTE_REMARK_PLUGINS = [...NOTE_SYNTAX_PLUGINS, remarkHideQueryMarkers];

// How many times each address was opened afresh (#627). Kept outside the page,
// as `noteSaves` is: a fresh mount must not take over a save of the file the
// address named before "Open what is here now".
const freshOpensByAddress = new Map<string, number>();

export type NotePlace = EditorPlace & {
  /** The space under the note that a heading jump adds was there. */
  tail: boolean;
};

/** How the shell, which remembers a position per history entry, asks for the
 * reader's place in the live editor and gives it back (#855). */
export type NotePlaceHandle = {
  /** Null when no editor shows the note. */
  read: () => NotePlace | null;
  /** `loading` while the note is being read; `no-editor` when it is shown
   * another way, or could not be read. */
  returnTo: (place: NotePlace) => "there" | "loading" | "no-editor";
};

/** The matches marked in Reading's body. The duplicate title heading keeps its
 * marks (it stays line-addressable) but is hidden, so its hits are neither
 * counted nor landed on (#585). */
function visibleSearchHits(body: HTMLElement | null): HTMLSpanElement[] {
  return Array.from(
    body?.querySelectorAll<HTMLSpanElement>("mark.search-hit") ?? [],
  ).filter((hit) => !hit.closest(".note-heading-duplicate"));
}

function sameElements(a: Element[], b: Element[]): boolean {
  return a.length === b.length && a.every((element, i) => element === b[i]);
}

/** What a Save or a Reload in Source is told once saving has ended. These go
 * when the reason has (#1071), and no other error does. */
const NO_NOTE_HERE =
  "There is no note at this address any more, so nothing was saved. Your text is still here.";
const OTHER_NOTE_HERE =
  "This note's address now opens a different note, so nothing was saved.";
const NO_NOTE_TO_LOAD =
  "There is no note at this address any more, so there is no latest version to load. Your text is still here.";
const NOTHING_TO_LOAD =
  "There is no latest version to load. Your text is still here.";
const NOTHING_SAVED = "Nothing was saved. Your text is still here.";
const SAVING_ENDED_ERRORS = [
  NO_NOTE_HERE,
  OTHER_NOTE_HERE,
  NO_NOTE_TO_LOAD,
  NOTHING_TO_LOAD,
  NOTHING_SAVED,
];

export function NotePage({
  onActiveNoteChange,
  onHeadingsChange,
  onCurrentHeadingChange,
  onTagSelect,
  propertiesCollapsedStorageKey,
  vaultRevision,
  writeEnabled: mayWrite,
  readOnlyVault = false,
  onCreateNoteFromLink,
  editRequestId,
  onWriteNotice,
  onDemoRefusal,
  demoMode = false,
  noteCandidates = [],
  vaults,
  noteWidth = DEFAULT_NOTE_WIDTH,
  placeRef,
  landedEntriesRef,
}: {
  onActiveNoteChange: (meta: ActiveNoteMeta | null) => void;
  onCurrentHeadingChange?: (line?: number) => void;
  /** The open note's headings as the table of contents lists them (#530),
   * for the shell's phone "On this page" chip; `[]` when none or no note. */
  onHeadingsChange?: (headings: NoteHeading[]) => void;
  /** Tags are per-Vault vocabularies, so tapping one hands the search dialog
   * this note's own Vault to pre-select in its filter (#144). */
  onTagSelect: (tag: string, vaultId: VaultId) => void;
  propertiesCollapsedStorageKey: string;
  /** `null` until the collection client has discovered anything. */
  vaultRevision: number | null;
  writeEnabled: boolean;
  /** The server has answered that this Vault takes no writes. Said on the
   * note itself, where the view switch would be: the reason used to live
   * only in a notice that came back with every note (#844). */
  readOnlyVault?: boolean;
  /** A click on a link to a note that does not exist (#851), written in the
   * note at `notePath`. Asked for only where the Vault can take a note. */
  onCreateNoteFromLink?: (
    vaultId: VaultId,
    link: NoteLinkRef,
    notePath: string,
  ) => void;
  editRequestId: number;
  onWriteNotice?: (message: string | null) => void;
  /** A demo_read_only refusal on save takes over entirely (#152): the app's
   * own sentence lands in the notice strip instead of the inline editor
   * error, and editing closes rather than inviting a retry. Returns whether
   * the error was a demo refusal. */
  onDemoRefusal?: (error: unknown) => boolean;
  /** #152: suppresses the held-drafts banner entirely, since it names and
   * links to the Settings surface withheld from a demo visitor. */
  demoMode?: boolean;
  noteCandidates?: NoteCandidate[];
  vaults: VaultSummary[];
  /** The Layout setting's cap on the note column (#698), drawn by
   * `note-content.css` from `data-note-width`. */
  noteWidth?: NoteWidth;
  /** Where the reader is in the live editor, for Back and Forward (#855). */
  placeRef?: Ref<NotePlaceHandle>;
  /** The history entries whose search has had its landing, kept by the shell
   * because this page goes away between notes. Coming back to one of them is
   * a return, which gives the reader's place and lands nowhere (#972). */
  landedEntriesRef?: RefObject<Set<string>>;
}) {
  const params = useParams<{ vaultId: string; slug: string }>();
  const location = useLocation();
  const navigate = useNavigate();
  const vaultId = params.vaultId ?? "";
  const slug = params.slug ?? "";
  // Exact reads show provenance whenever more than one Vault is enabled
  // (#140) — unlike collection surfaces, independent of the browsing scope:
  // a note's own Vault is never ambiguous just because scope is narrowed
  // elsewhere.
  const activeVault = vaults.find((vault) => vault.vault_id === vaultId);
  const vaultName =
    vaults.length > 1 ? (activeVault?.name ?? vaultId) : undefined;
  // No Vault condition blocks a save before it is attempted (#372). A sync
  // conflict (ADR-30) or a sync stopped on files changed by hand halts only
  // commit and sync; the note's own writes still land on disk. Saves the
  // server refuses surface through autosave's own status below.
  const [note, setNote] = useState<Note | null>(null);
  const [noteLinks, setNoteLinks] = useState<NoteLinks | null>(null);
  const [loading, setLoading] = useState(true);
  // The last read's failure, with the note it was of and that note's Vault as
  // it was then.
  const [failure, setFailure] = useState<{
    error: ReadFailure;
    noteKey: string;
    vault: VaultSummary | undefined;
  } | null>(null);
  const error = failure?.error ?? null;
  // The note whose Vault's folder the server has been asked to look at.
  const [folderCheckedFor, setFolderCheckedFor] = useState<string | null>(null);
  const [isEditing, setIsEditing] = useState(false);
  // An upload reads the Vault's link style after re-reading the Vault list,
  // so it needs the Vault as it stands then, not as this render saw it.
  const latestVaultRef = useRef(activeVault);
  useEffect(() => {
    latestVaultRef.current = activeVault;
  }, [activeVault]);
  // The style can change outside Hatchdoor, so opening the editor re-reads it.
  useEffect(() => {
    if (isEditing) {
      void refreshVaultCollection();
    }
  }, [isEditing]);
  const [draftContent, setDraftContent] = useState("");
  const [editBaseHash, setEditBaseHash] = useState("");
  const [draftNotice, setDraftNotice] = useState<string | null>(null);
  const [draftStale, setDraftStale] = useState(false);
  // What the inline write surface says when a draft outlived a crash, a reload
  // or a service-worker update (#330). Source mode has `draftNotice` for the
  // same job; the inline editor has no open/close moment to hang one on.
  const [recoveredDraftNotice, setRecoveredDraftNotice] = useState<
    string | null
  >(null);
  // A draft put back into the body and still owed to the vault (#330). Held
  // until autosave can take it, which is not the commit the note lands on.
  const [restoredCommit, setRestoredCommit] = useState<string | null>(null);
  // True once a block-editor autosave hits demo_read_only (#152): the app's
  // notice-strip sentence already covers it, so the generic autosave-error
  // banner below stays suppressed for the rest of this note session — the
  // same permanent-for-this-session lifetime `useNoteAutosave` itself gives
  // its own stopped state once a save fails.
  const [autosaveDemoRefusal, setAutosaveDemoRefusal] = useState(false);
  const [conflict, setConflict] = useState(false);
  // The disk version a conflict review compares against, tagged with the note
  // it was read for (#331). The route reuses this component across notes, so
  // an untagged copy outlived navigation and a review opened on one note could
  // resolve into another: "Keep draft on latest" then saved the second note's
  // text under the first note's slug and current hash, which the server has
  // no way to refuse.
  const [conflictDisk, setConflictDisk] = useState<{
    noteKey: string;
    note: Note;
  } | null>(null);
  const [noteChangedOnDisk, setNoteChangedOnDisk] = useState(false);
  // The URL's slug now names a different file than the note this page opened
  // (#627). Slugs move when a same-named note appears earlier in path order
  // (ADR-24); from then on every read and write by slug would reach that other
  // note, so the page stops saving and points at where its note went.
  const [noteMoved, setNoteMoved] = useState(false);
  // The URL's slug names no note any more (#974). Where the opened note went,
  // if anywhere, is `movedLookup`'s to say, as for a moved one.
  const [addressEmpty, setAddressEmpty] = useState(false);
  /** Whether that is because the whole Vault went (#1039). Says nothing while
   * `addressEmpty` is false. */
  const [emptyWithVault, setEmptyWithVault] = useState(false);
  /** A save was refused because the reader may only read the Vault now. */
  const [accessLost, setAccessLost] = useState(false);
  const accessLostRef = useRef(false);
  accessLostRef.current = accessLost;
  /** The one look after a refusal, until the next news of the Vaults. */
  const lookAfterRefusalRef = useRef<symbol | null>(null);
  const unansweredLookRef = useRef(false);
  const [editorError, setEditorError] = useState<string | null>(null);
  const [inlineDirty, setInlineDirty] = useState(false);
  // The live editor has focus: text may be sitting in it that no save has
  // seen yet, which is what the revision guard and the reload hold watch.
  const [editorFocused, setEditorFocused] = useState(false);
  const liveEditorRef = useRef<LiveEditorHandle | null>(null);
  const onScreenRef = useRef(false);
  useEffect(() => {
    onScreenRef.current = true;
    return () => {
      onScreenRef.current = false;
    };
  }, []);
  // Rendered page instead of the editor, remembered per browser (#541).
  const [readingView, setReadingView] = useState<boolean>(
    () => safeGetItem(READING_VIEW_KEY) === "1",
  );
  // Each listed heading's line in the note body, for the jumps below.
  const headingLinesRef = useRef(new Map<string, number>());
  const [askLeaveSource, setAskLeaveSource] = useState(false);
  // The row with the save state and the view switch, watched so the top bar
  // can take over the save state once the row has scrolled out of view.
  const [inlineActionsEl, setInlineActionsEl] = useState<HTMLElement | null>(
    null,
  );
  const [saveStateAway, setSaveStateAway] = useState(false);
  useEffect(() => {
    if (!inlineActionsEl || typeof IntersectionObserver === "undefined") {
      setSaveStateAway(false);
      return;
    }
    const observer = new IntersectionObserver(([entry]) =>
      setSaveStateAway(!entry.isIntersecting),
    );
    observer.observe(inlineActionsEl);
    return () => observer.disconnect();
  }, [inlineActionsEl]);
  const [editorSearchHits, setEditorSearchHits] = useState(0);
  const [saving, setSaving] = useState(false);
  const [runningSave, trackSave] = useRunningSave();
  // The phone remembers its own answer (#530): a grid opened once on a wide
  // screen used to stay open on every phone visit, where it costs the
  // first screen. Both start folded.
  const isMobile = useIsMobile(920);
  const propertiesCollapsedKey = isMobile
    ? `${propertiesCollapsedStorageKey}.mobile`
    : propertiesCollapsedStorageKey;
  const [propertiesCollapsed, setPropertiesCollapsed] = useState<boolean>(
    () => {
      return safeGetItem(propertiesCollapsedKey) !== "0";
    },
  );
  // Pre-#137 drafts recovered into Settings (#151): named here, not silently
  // acted on. Dismissing is per view, not persisted — it returns on every
  // load until the last held draft is dealt with.
  const [heldDraftsPresent, setHeldDraftsPresent] = useState(
    () => listHeldDrafts().length > 0,
  );
  // Another tab takes its own back when it types on or saves (#1006).
  useEffect(
    () => onDraftHeld(() => setHeldDraftsPresent(listHeldDrafts().length > 0)),
    [],
  );
  const [heldDraftsBannerDismissed, setHeldDraftsBannerDismissed] =
    useState(false);
  // Reading's body and the matches marked in it. The body is state, not a
  // ref, so the matches are counted again when it comes on screen: after the
  // skeleton, and on a switch from Editing (#884).
  const [readingBody, setReadingBody] = useState<HTMLDivElement | null>(null);
  const [readingHits, setReadingHits] = useState<HTMLSpanElement[]>([]);
  const [activeSearchHit, setActiveSearchHit] = useState(0);
  // Bumped on every arrival at a note, and to open the address afresh: the
  // "gone" notice's button (#627), which must not carry this note's editor
  // state, pending saves or draft target onto the file the address names now.
  // A return to a note is a new visit too, so a save still out from the last
  // one is never booked against it (#658). Adjusted during render, so no
  // render ever pairs the new address with the old visit.
  const [visit, setVisit] = useState(0);
  const address = `${vaultId}:${slug}`;
  const [visitedAddress, setVisitedAddress] = useState(address);
  if (visitedAddress !== address) {
    setVisitedAddress(address);
    setVisit((current) => current + 1);
  }
  const noteKey = `${vaultId}:${slug}#${visit}`;
  // Which note a visit is of, for autosave: a return keeps it, so the return
  // takes over a save the last visit left out instead of racing it (#803).
  // Opening the address afresh changes it, since the address may name
  // another file by then (#627).
  const noteId = `${address}~${freshOpensByAddress.get(address) ?? 0}`;
  const currentNoteKeyRef = useRef(noteKey);
  // Who types this visit's drafts, for telling them from another tab's.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const writer = useMemo(() => newDraftWriter(), [noteKey]);
  // Only ever the open note's own disk version, whatever is left in state.
  const conflictNote =
    conflictDisk && conflictDisk.noteKey === noteKey ? conflictDisk.note : null;
  /** Record the disk version read for `forKey`, unless the user has moved on
   * to another note while the read was in flight. */
  const showConflictFor = useCallback((forKey: string, disk: Note) => {
    if (forKey === currentNoteKeyRef.current) {
      setConflictDisk({ noteKey: forKey, note: disk });
    }
  }, []);
  // The save Source sent last. The Vault can report it before it is answered.
  const sourceSaveRef = useRef<Promise<unknown> | null>(null);
  const lastEditRequestIdRef = useRef(editRequestId);
  // `null` until a revision is known. The first one observed is the revision
  // the open note was already read at, not a change to it.
  const lastHandledRevisionRef = useRef<number | null>(null);
  const autosaveRef = useRef<ReturnType<typeof useNoteAutosave> | null>(null);
  const editVersionRef = useRef(0);
  // How many reads of a note were asked for, and which of them the page took
  // last. One asked for before that says less than the page knows (#1008).
  const readsRef = useRef(0);
  const takenReadRef = useRef(0);
  const editingRef = useRef(isEditing);
  editingRef.current = isEditing;
  // The version the Source editor's save is checked against, and whether the
  // collection changed at all while it was open (the links may have moved).
  const sourceBaseHashRef = useRef("");
  sourceBaseHashRef.current = editBaseHash || (note?.content_hash ?? "");
  const revisionMovedWhileEditingRef = useRef(false);
  useEffect(() => {
    if (isEditing) {
      revisionMovedWhileEditingRef.current = false;
    }
  }, [isEditing]);
  const autosaveStatusRef = useRef<string>("idle");
  const editorFocusedRef = useRef(false);
  // The newest text typed in place, and Source's own.
  const latestContentRef = useRef("");
  const sourceContentRef = useRef("");
  sourceContentRef.current = draftContent;
  const newestText = useCallback(
    () =>
      editingRef.current ? sourceContentRef.current : latestContentRef.current,
    [],
  );
  currentNoteKeyRef.current = noteKey;

  // Which note `note` was read for. The route reuses this component, so on the
  // render where the key changes `note` still holds the previous note until
  // the new one's read lands.
  const noteLoadedForRef = useRef<string | null>(null);

  // Draft persistence (#330). One writer serves both write surfaces: source
  // mode's textarea and the live editor, including text still sitting in the
  // editor, which until now existed nowhere but React state and died with the
  // tab.
  //
  // In source mode the draft is based on the hash the editor saves against; in
  // inline mode autosave keeps moving that hash forward and reports each new
  // one through `onSaved`, so the note's own hash is the current base.
  //
  // While `note` is still the one being left, `vaultId` already names the next
  // note's Vault, and the editor going away commits its last text in that very
  // commit. The target then stays where it was, on the note left (#901).
  const draftTargetRef = useRef<DraftTarget | null>(null);
  if (!note) {
    draftTargetRef.current = null;
  } else if (noteLoadedForRef.current === noteKey) {
    draftTargetRef.current = {
      vaultId,
      relativePath: note.relative_path,
      baseContentHash: isEditing
        ? editBaseHash || note.content_hash
        : note.content_hash,
      writer,
    };
  }
  // Where a scheduled write is going is captured when it is scheduled, not read
  // when it fires: opening another note moves the target, and a timer left over
  // from the previous one would otherwise file its text under the new note.
  const draftPendingRef = useRef<{
    target: DraftTarget;
    content: string;
  } | null>(null);
  const draftTimerRef = useRef<number | null>(null);
  // Only copies written by this visit may advance through our save chain.
  // Matching the timestamp and text leaves another tab's held edit alone.
  const lastWrittenDraftRef = useRef<NoteDraft | null>(null);
  // The draft this visit brought back, by an earlier visit, a page load before
  // this one, or another tab. Null again once this visit has written or dropped
  // a draft of its own.
  const restoredDraftRef = useRef<NoteDraft | null>(null);
  // The last copy each visit wrote, kept past leaving its note: that note's
  // save can come back after the page moved on, and its newer held edit is
  // still based on our own write (#695). Keyed by `noteDraftKey`; an entry
  // is kept only while the store holds that copy, and goes when the note's
  // next save reply is booked.
  const leftDraftsRef = useRef<Map<string, NoteDraft>>(new Map());
  // The last document the vault is known to hold, by a read, a confirmed save
  // or a refused one, or null from the moment text is sent until one of them
  // says more.
  // Text that is no different gets no draft: Source opened and left untouched
  // would be reported as an unsaved edit once the note changed (#1000).
  // A debounced write can be scheduled before a save and fire after it, and
  // recreating the draft then would leave text the vault already has sitting in the store under a hash
  // that has moved on: `onSaved` cleared it a moment earlier, and the next
  // visit to the note would report a held edit that was in fact saved (#330).
  // The hash says which version that was: the server may end the text it was
  // sent with a line break, so a read of it need not hold the same text.
  const savedContentRef = useRef<HeldText | null>(null);
  // Counts the sends and the disk versions taken over, so a read or an answer
  // that one overtook does not say what the vault holds.
  const sendsRef = useRef(0);
  // Set once a draft write is refused, until one lands again: with site data blocked, storage
  // full, or a browser set to clear on exit, a silent failure is
  // indistinguishable from a working store, and the editor goes on promising a
  // safety net that is not there.
  const [draftStorageBlocked, setDraftStorageBlocked] = useState(false);
  // Another tab saved the text this page shows, or the reader discarded its
  // copy there, so the browser holds none until the next draft is written
  // (#1010).
  const [copyGone, setCopyGone] = useState(false);

  /** Whether the vault is known to hold this text already. */
  const vaultHolds = useCallback(
    (text: string) => vaultHeld(savedContentRef.current, text),
    [],
  );

  const cancelDraftWrite = useCallback(() => {
    if (draftTimerRef.current !== null) {
      window.clearTimeout(draftTimerRef.current);
      draftTimerRef.current = null;
    }
    draftPendingRef.current = null;
  }, []);

  /** Forget in Settings the draft this visit brought back, if another tab moved
   * it there: this page holds that text and what was typed on in it. Only once:
   * a copy that comes there later is of a tab that still shows it. */
  const dropRestoredCopy = useCallback(() => {
    const restored = restoredDraftRef.current;
    restoredDraftRef.current = null;
    if (restored?.writer) {
      const { vaultId, relativePath, writer, content } = restored;
      const saved = vaultHolds(content);
      dropMovedCopy(vaultId, relativePath, writer, content, saved);
    }
  }, [vaultHolds]);

  /** Remove this visit's own copy, once the page holds nothing newer than what
   * the vault has. Left behind it would be restored over that text on the
   * next visit (#990). It is in Settings when another tab's took its place,
   * and that one stays (#1006). */
  const dropOwnDraft = useCallback(
    (forVault: string, relativePath: string, by: DraftWriter) => {
      if (storedCopyOf(lastWrittenDraftRef.current, forVault, relativePath)) {
        clearNoteDraft(forVault, relativePath);
      }
      lastWrittenDraftRef.current = null;
      dropMovedCopy(forVault, relativePath, by);
      dropRestoredCopy();
    },
    [dropRestoredCopy],
  );

  /** Write the draft immediately, optionally for content the debounce has not
   * seen yet (the unload flush knows the newest document before this does). */
  const writeDraftNow = useCallback(
    (override?: string) => {
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
        draftTimerRef.current = null;
      }
      const pending = draftPendingRef.current;
      draftPendingRef.current = null;
      const target =
        override === undefined
          ? (pending?.target ?? null)
          : draftTargetRef.current;
      const content = override ?? pending?.content ?? null;
      if (content === null || !target) {
        return;
      }
      // Nothing to rescue: this is the document on disk. A copy written before
      // the text was changed back to it is no longer wanted either.
      if (vaultHolds(content)) {
        dropOwnDraft(target.vaultId, target.relativePath, target.writer);
        return;
      }
      // The draft brought back, with nothing typed in it: it stays its writer's,
      // who can still be typing in another tab or have saved it since.
      // `guardDraft` keeps it when another tab erases it unsaved.
      const restored = restoredDraftRef.current;
      if (
        restored?.writer &&
        restored.vaultId === target.vaultId &&
        restored.relativePath === target.relativePath &&
        restored.content === content &&
        restored.baseContentHash === target.baseContentHash
      ) {
        return;
      }
      const draft: NoteDraft = {
        vaultId: target.vaultId,
        relativePath: target.relativePath,
        content,
        baseContentHash: target.baseContentHash,
        savedAt: Date.now(),
        writer: target.writer,
      };
      const stored = saveNoteDraft(target.vaultId, target.relativePath, draft, {
        own: lastWrittenDraftRef.current,
        onHeld: () => {
          setHeldDraftsPresent(true);
          setHeldDraftsBannerDismissed(false);
          setRecoveredDraftNotice(null);
        },
      });
      if (!stored) {
        setDraftStorageBlocked(true);
      } else {
        setDraftStorageBlocked(false);
        setCopyGone(false);
        lastWrittenDraftRef.current = draft;
        dropRestoredCopy();
      }
    },
    [dropOwnDraft, dropRestoredCopy, vaultHolds],
  );

  // Another tab can erase the draft this page shows.
  useEffect(
    () =>
      guardDraft(
        writer,
        () => {
          const own = lastWrittenDraftRef.current;
          return own && !vaultHolds(own.content) ? own : null;
        },
        (became, content) => {
          if (became === "held") {
            setHeldDraftsBannerDismissed(false);
          } else if (became === "refused") {
            setDraftStorageBlocked(true);
          } else {
            // No draft is kept of it from here on, and no notice says so.
            setCopyGone(true);
            if (became === "saved" && savedContentRef.current) {
              // The next read says which version that is. Not while a send of
              // this page is unanswered, which can have replaced it.
              savedContentRef.current = { content, hash: null };
            }
          }
        },
      ),
    [vaultHolds, writer],
  );

  const scheduleDraftWrite = useCallback(
    (content: string) => {
      const target = draftTargetRef.current;
      if (!target) {
        return;
      }
      draftPendingRef.current = { target, content };
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
      }
      draftTimerRef.current = window.setTimeout(() => {
        draftTimerRef.current = null;
        writeDraftNow();
      }, DRAFT_WRITE_DEBOUNCE_MS);
    },
    [writeDraftNow],
  );

  /** Call as text is sent. Until that is answered nobody knows what the vault
   * holds, so text changed back meanwhile gets a draft too (#990), and so does
   * the text it was known to hold sent again, which had none. */
  const forgetSavedContent = useCallback(
    (sending: string) => {
      const hadNoDraft = vaultHolds(sending);
      sendsRef.current += 1;
      savedContentRef.current = null;
      if (hadNoDraft && draftPendingRef.current === null) {
        scheduleDraftWrite(sending);
      }
    },
    [scheduleDraftWrite, vaultHolds],
  );

  // A property's open field keeps its text to itself, so it is asked for it
  // before the listeners below and autosave's write the draft, send what is
  // unsaved and ask before closing (#974). Registered ahead of theirs, for as
  // long as the page lives: Chrome runs a window's own `beforeunload` and
  // `pagehide` listeners in the order they were added, capture or not.
  const openFieldRef = useRef<(() => void) | null>(null);
  // State too, so that the page is drawn again when the field closes (#1071).
  const [propertyFieldOpen, setPropertyFieldOpen] = useState(false);
  const handleFieldOpen = useCallback((handOver: (() => void) | null) => {
    openFieldRef.current = handOver;
    setPropertyFieldOpen(handOver !== null);
  }, []);

  // Writing can end while somebody types. The editor and autosave stay until
  // that text is saved or refused, since taking them away would drop it with
  // nothing said (#1039). A demo ends at once: nothing there is anybody's.
  const wroteInRef = useRef<string | null>(null);
  if (mayWrite) {
    wroteInRef.current = noteKey;
  }
  const writeEnabled =
    mayWrite ||
    (!demoMode &&
      !autosaveDemoRefusal &&
      wroteInRef.current === noteKey &&
      (inlineDirty || isEditing || editorFocused || propertyFieldOpen));
  const mayOnlyRead = !mayWrite && activeVault?.access?.level === "read";
  const accessEnded =
    !noteMoved &&
    !addressEmpty &&
    (accessLost || (mayOnlyRead && (inlineDirty || isEditing)));
  /** Not this one note but its whole Vault takes no more saves. */
  const vaultClosed =
    accessEnded || (addressEmpty && !noteMoved && emptyWithVault);
  useEffect(() => {
    const handOver = () => openFieldRef.current?.();
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        handOver();
      }
    };
    window.addEventListener("beforeunload", handOver);
    window.addEventListener("pagehide", handOver);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("beforeunload", handOver);
      window.removeEventListener("pagehide", handOver);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  // The debounce window is exactly what a closing tab falls into, so the draft
  // is forced out synchronously before the document can be torn down. This runs
  // independently of the autosave flush: the network send can be refused (an
  // oversized keepalive body, an unreachable vault) and reports nothing back to
  // a page that no longer exists. Unmounting — leaving the note for another
  // part of the app — gets the same treatment.
  useEffect(() => {
    const flush = () => writeDraftNow();
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        writeDraftNow();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("pagehide", flush);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("pagehide", flush);
      writeDraftNow();
    };
  }, [writeDraftNow]);

  // The path of the note open under this key, the note's identity (#627).
  // Every read below goes by slug, which can come back naming another file.
  const openPathRef = useRef<string | null>(null);
  openPathRef.current =
    note && noteLoadedForRef.current === noteKey ? note.relative_path : null;
  // The same value, fixed for this render's save closures: a queued save
  // drained after navigation must carry the path of the slug it was made
  // with, not the next note's.
  const openPathAtRender = openPathRef.current ?? undefined;
  const noteMovedRef = useRef(false);
  noteMovedRef.current = noteMoved;
  const addressEmptyRef = useRef(false);
  addressEmptyRef.current = addressEmpty;
  /** The address names nothing because its whole Vault went, not the note. */
  const vaultGoneRef = useRef(false);
  vaultGoneRef.current = addressEmpty && emptyWithVault;
  const [movedLookup, setMovedLookup] = useState<MovedLookup>({
    kind: "pending",
  });
  const [lookupAttempt, setLookupAttempt] = useState(0);
  /** The server said the slug names no note: ask who is at the opened path,
   * again if it was asked before. */
  const flagSavingEnded = useCallback((why: SavingEnded) => {
    // The refs at once: the answer to what `handleSavingEnded` asks can be
    // there before the page is drawn.
    if (why === "access") {
      accessLostRef.current = true;
      setAccessLost(true);
      return;
    }
    addressEmptyRef.current = true;
    vaultGoneRef.current = why === "vault";
    setAddressEmpty(true);
    setEmptyWithVault(why === "vault");
    // Nothing on disk to compare with.
    setNoteChangedOnDisk(false);
    setConflictDisk(null);
    setLookupAttempt((current) => current + 1);
  }, []);
  // A Rename, Move or Archive made here names where it took the note
  // (`useNoteActions`' router state), which is the one way this page can tell
  // its own note moving under a kept slug from another file taking the slug.
  const movedHere = location.state as NoteMovedHere | null;
  const movedHereRef = useRef(movedHere);
  movedHereRef.current = movedHere;

  // No page looks for the draft of a note that is gone, so on the way out it
  // goes where Settings lists it, as "Open what is here now" does (#974).
  const holdDraft = useCallback((forVault: string, relativePath: string) => {
    if (holdNoteDraft(forVault, relativePath)) {
      setHeldDraftsPresent(true);
      setHeldDraftsBannerDismissed(false);
    }
  }, []);
  /** The same for a note left before its save was refused at `oldSlug`. Only
   * one that answers at another address keeps its draft for that visit; when
   * the server cannot say, Settings still finds the note by its path. */
  const holdDraftIfGone = useCallback(
    async (forVault: string, relativePath: string, oldSlug: string) => {
      const found = await findNoteAtPath(forVault, relativePath);
      if (!found || found === oldSlug) {
        holdDraft(forVault, relativePath);
      }
    },
    [holdDraft],
  );

  const clearSavingEndedError = useCallback(() => {
    // That the note is there says nothing of whether the reader may write.
    const mayNotWrite = accessLostRef.current;
    setEditorError((current) =>
      current !== null &&
      SAVING_ENDED_ERRORS.includes(current) &&
      !(mayNotWrite && current === NOTHING_SAVED)
        ? null
        : current,
    );
  }, []);

  /** A note read by slug, kept only when it is still the note this page
   * opened. Anything else is the slug's new holder: the page flags the move
   * and shows none of it, since its text would be offered as this note's. */
  const ownNoteOrMoved = useCallback(
    (
      read: Note,
      openPath: string | null = openPathRef.current,
    ): Note | null => {
      setAddressEmpty(false);
      const handoff = movedHereRef.current;
      const movedByThisApp =
        handoff?.movedFrom === openPath &&
        handoff.movedTo === read.relative_path;
      if (
        openPath !== null &&
        read.relative_path !== openPath &&
        !movedByThisApp
      ) {
        setNoteMoved(true);
        return null;
      }
      // The slug names this note again, as when the note that took it was
      // deleted: saving can carry on from the version just read.
      if (noteMovedRef.current) {
        setNoteMoved(false);
      }
      clearSavingEndedError();
      return read;
    },
    [clearSavingEndedError],
  );

  /** The page's note is at another path now: a draft of its text goes along,
   * since no visit looks for it at the old path. */
  const moveDraftTo = useCallback(
    (relativePath: string) => {
      const target = draftTargetRef.current;
      if (!target || target.relativePath === relativePath) {
        return;
      }
      const own = lastWrittenDraftRef.current;
      const atOldPath = storedCopyOf(own, target.vaultId, target.relativePath);
      draftTargetRef.current = { ...target, relativePath };
      if (!atOldPath && draftPendingRef.current === null) {
        return;
      }
      writeDraftNow(newestText());
      // Unless the store refused the new copy, which leaves the old as it was.
      if (atOldPath && lastWrittenDraftRef.current !== own) {
        clearNoteDraft(target.vaultId, target.relativePath);
      }
    },
    [newestText, writeDraftNow],
  );

  const notePath = vaultNoteUrl(vaultId, slug);

  const loadNote = useCallback(
    /** Resolves true when the read found this page's note. Its text stays out
     * of a page that has text of its own by then (#1008); with `protectEditor`,
     * also of one with Source open or the caret in the note. */
    async (hardReload: boolean, protectEditor = false): Promise<boolean> => {
      const asked = (readsRef.current += 1);
      const editVersion = editVersionRef.current;
      const sends = sendsRef.current;
      const earlierSaveOut = noteSaves.out.has(noteId);
      // Otherwise the failure stays up until this read answers: cleared with
      // no note to show, the page would say the note no longer exists.
      if (hardReload) {
        setFailure(null);
      }
      // Taken before the skeleton clears `note`: reopening the same note after
      // the source editor closes is still a reload of this note (#627).
      const openPath = openPathRef.current;
      // Kept while this note is open, so a refused read still has it to show.
      if (hardReload && openPath === null) {
        setNote(null);
      }

      try {
        const read = () =>
          readJson<VaultQualifiedNote>(notePath, "Failed loading note");
        let json = await read();
        const earlier = earlierSaveOut ? noteSaves.left.get(noteId) : undefined;
        if (
          earlier?.ok &&
          heldAfterSave(earlier, json.note)?.hash !== json.note.content_hash
        ) {
          // That save landed during the read, which shows the text before it.
          json = await read();
        }
        if (
          noteKey !== currentNoteKeyRef.current ||
          asked < takenReadRef.current
        ) {
          return false;
        }
        setFailure(null);
        // A reload never trades the open note for another one (#627). Only
        // the first read under a key decides which note that is.
        // The path is the one held now, not when the read was asked for: with
        // no note open yet, any file would have done (#1008).
        const heldPath = openPathRef.current;
        takenReadRef.current = asked;
        if (!ownNoteOrMoved(json.note)) {
          return false;
        }
        openPathRef.current = json.note.relative_path;
        if (heldPath !== null && heldPath !== json.note.relative_path) {
          moveDraftTo(json.note.relative_path);
        }
        // A clean editor when the request left may no longer be clean when
        // it returns. Even an edit already saved during this read makes its
        // snapshot too old to replace the editor or seed the next save hash.
        // The first answer under a key has nothing of this note to replace.
        if (
          noteLoadedForRef.current === noteKey &&
          (editVersion !== editVersionRef.current ||
            sends !== sendsRef.current ||
            autosaveRef.current?.hasUnsaved() ||
            (protectEditor && (editingRef.current || editorFocusedRef.current)))
        ) {
          // The page's own save can be read before it is answered.
          const out = noteSaves.out.get(noteId)?.settled;
          void Promise.resolve(out).then(() => {
            if (
              noteKey === currentNoteKeyRef.current &&
              asked === takenReadRef.current &&
              !autosaveRef.current?.isOwnWrite(json.note.content_hash)
            ) {
              setNoteChangedOnDisk(true);
            }
          });
          setNote((prev) => prev && besideOwnText(prev, json.note));
          return true;
        }
        noteLoadedForRef.current = noteKey;
        if (!editingRef.current) {
          setNoteChangedOnDisk(false);
        }
        const saved = savedContentRef.current;
        if (saved && json.note.content_hash !== saved.hash) {
          // Written by someone else since: what this page saved is no longer
          // on disk, so typing it again is an edit to keep. A draft still
          // waiting to be written of the save itself is not.
          if (draftPendingRef.current?.content === saved.content) {
            cancelDraftWrite();
          }
          savedContentRef.current = null;
        }
        // A save sent meanwhile, or one an earlier visit left out, can still
        // replace what was read. The answer to that one says what became of
        // it, after the read or before.
        const learn = (held: HeldText | null) => {
          if (held && sends === sendsRef.current) {
            savedContentRef.current = held;
          }
        };
        const stillOut = noteSaves.out.get(noteId);
        if (!earlierSaveOut) {
          learn({ content: json.note.content, hash: json.note.content_hash });
        } else if (!stillOut) {
          learn(heldAfterSave(earlier, json.note));
        } else {
          void stillOut.settled.then((ended) => {
            const held = heldAfterSave(ended, json.note);
            if (noteKey === currentNoteKeyRef.current) learn(held);
            if (held && sends === sendsRef.current) {
              // Written of that very text while nobody knew it was saved, and
              // perhaps moved to Settings by another tab since.
              const path = json.note.relative_path;
              clearNoteDraft(vaultId, path, held.content, writer);
            }
          });
        }
        setNote((prev) => (isNoteEqual(prev, json.note) ? prev : json.note));
        return true;
      } catch (err) {
        if (
          noteKey !== currentNoteKeyRef.current ||
          asked < takenReadRef.current
        ) {
          return false;
        }
        const why = savingEndedBy(err);
        if (openPath !== null && why) {
          takenReadRef.current = asked;
          flagSavingEnded(why);
        }
        if (why === "vault" && !editingRef.current) {
          // Somebody who lost the Vault has nothing of it left to read. Text
          // of their own stays, what an open field still holds included.
          openFieldRef.current?.();
          if (!autosaveRef.current?.hasUnsaved()) {
            // An edit from an earlier visit has no note to wait for.
            if (openPath !== null) holdDraft(vaultId, openPath);
            setNote(null);
            // Its editor goes with it, and need not say that it lost focus.
            editorFocusedRef.current = false;
            setEditorFocused(false);
          }
        }
        setFailure({
          error: asReadFailure(err, "Unknown note loading error"),
          noteKey,
          vault: latestVaultRef.current,
        });
        return false;
      }
    },
    [
      cancelDraftWrite,
      flagSavingEnded,
      holdDraft,
      moveDraftTo,
      noteId,
      noteKey,
      notePath,
      ownNoteOrMoved,
      vaultId,
      writer,
    ],
  );

  /** Puts the disk's version behind Source, which alone holds the reader's
   * text from then on. */
  const adoptDiskVersion = useCallback((disk: Note) => {
    sendsRef.current += 1;
    savedContentRef.current = {
      content: disk.content,
      hash: disk.content_hash,
    };
    setNote(disk);
    setEditBaseHash(disk.content_hash);
    autosaveRef.current?.discard();
    autosaveRef.current?.resume(disk.content_hash);
    setInlineDirty(false);
  }, []);

  /** Whether the disk holds what Source shows. There is nothing to compare
   * then: that version is taken as the one Source is an edit of (#1010). Not
   * once Source is closed, nor over other text typed in place that waits. */
  const tookSameText = useCallback(
    (disk: Note): boolean => {
      const text = sourceContentRef.current;
      const otherTextWaits =
        autosaveRef.current?.hasUnsaved() &&
        !isSameText(latestContentRef.current, text);
      if (
        !editingRef.current ||
        otherTextWaits ||
        !isSameText(text, disk.content)
      ) {
        return false;
      }
      adoptDiskVersion(disk);
      cancelDraftWrite();
      clearNoteDraft(vaultId, disk.relative_path, text, writer);
      dropOwnDraft(vaultId, disk.relative_path, writer);
      setConflict(false);
      setConflictDisk(null);
      setNoteChangedOnDisk(false);
      setDraftStale(false);
      setDraftNotice(null);
      setRecoveredDraftNotice(null);
      setEditorError(null);
      return true;
    },
    [adoptDiskVersion, cancelDraftWrite, dropOwnDraft, vaultId, writer],
  );

  /** Once text that was refused can be saved: what was typed in place is sent
   * again, and Source's waits for its Save. */
  const sendRefusedText = useCallback(() => {
    if (editingRef.current) {
      clearSavingEndedError();
    } else {
      autosaveRef.current?.retry(latestContentRef.current);
    }
  }, [clearSavingEndedError]);

  // Whether the note being edited, in Source or in place, differs on disk
  // from the version its save is checked against. A failed read says nothing
  // either way: the save itself is still refused when the note moved on.
  const flagIfChangedOnDisk = useCallback(async () => {
    const inSource = editingRef.current;
    let base = sourceBaseHashRef.current;
    if (inSource && autosaveRef.current) {
      // The Vault can report the page's own save before that save is answered,
      // and until then its text looks like someone else's (#990).
      base = await autosaveRef.current.hashAfterSaves(base);
    }
    const asked = (readsRef.current += 1);
    try {
      const res = await apiFetch(notePath);
      if (
        noteKey !== currentNoteKeyRef.current ||
        editingRef.current !== inSource
      ) {
        return;
      }
      if (res.status === 404) {
        const { code } = (await res.json().catch(() => ({}))) as {
          code?: string;
        };
        if (
          noteKey !== currentNoteKeyRef.current ||
          editingRef.current !== inSource
        ) {
          return;
        }
        if (code === NOTE_NOT_FOUND_CODE || code === VAULT_NOT_FOUND_CODE) {
          flagSavingEnded(code === VAULT_NOT_FOUND_CODE ? "vault" : "note");
        } else {
          setNoteChangedOnDisk(true);
        }
        return;
      }
      if (!res.ok) {
        return;
      }
      const json = (await res.json()) as VaultQualifiedNote;
      if (inSource) {
        // What was read can be Source's own save, not answered yet (#990).
        await sourceSaveRef.current?.catch(() => {});
      }
      if (
        !onScreenRef.current ||
        noteKey !== currentNoteKeyRef.current ||
        editingRef.current !== inSource
      ) {
        return;
      }
      if (asked < takenReadRef.current) {
        return;
      }
      if (noteMovedRef.current) {
        if (json.note.relative_path !== openPathRef.current) {
          // Still another file: its text says nothing about this note's.
          return;
        }
        setNoteMoved(false);
        if (inSource) {
          clearSavingEndedError();
        }
      }
      const onDisk = json.note.content_hash;
      // With nothing refused there is no edit to compare with the disk, and a
      // save still out can be what changed it.
      const waiting =
        inSource ||
        autosaveStatusRef.current === "error" ||
        autosaveStatusRef.current === "conflict";
      if (
        waiting &&
        onDisk !== base &&
        !autosaveRef.current?.isOwnWrite(onDisk)
      ) {
        // A read still out from before this look cannot take the word back.
        takenReadRef.current = asked;
        const sameNote = json.note.relative_path === openPathRef.current;
        if (
          sameNote &&
          !inSource &&
          isSameText(latestContentRef.current, json.note.content)
        ) {
          // Sent again, it is found saved, and autosave carries on.
          autosaveRef.current?.retry(latestContentRef.current);
        } else if (!sameNote || !tookSameText(json.note)) {
          setNoteChangedOnDisk(true);
        }
      }
      // The note is back, or another took its address. Either way the text
      // that was refused can be sent again, and the server says which.
      if (addressEmptyRef.current) {
        setAddressEmpty(false);
        sendRefusedText();
      }
    } catch {
      // Unreachable for now; the next revision asks again.
    }
  }, [
    clearSavingEndedError,
    flagSavingEnded,
    noteKey,
    notePath,
    sendRefusedText,
    tookSameText,
  ]);

  const saveWithAccessBack = useCallback(() => {
    if (accessLostRef.current) {
      accessLostRef.current = false;
      setAccessLost(false);
      sendRefusedText();
    }
  }, [sendRefusedText]);

  /** The Vault takes saves again, or nobody could say that it does not. */
  const saveWithVaultBack = useCallback(() => {
    saveWithAccessBack();
    if (vaultGoneRef.current) {
      vaultGoneRef.current = false;
      addressEmptyRef.current = false;
      setAddressEmpty(false);
      sendRefusedText();
    }
  }, [saveWithAccessBack, sendRefusedText]);

  /** Takes a save's refusal that says why no later one can land. That can be
   * over before the answer arrives, and the page has heard so by then, so it
   * looks once for itself (#1071). Once until the next news of the Vaults: a
   * server that says yes and refuses is not asked for ever. */
  const handleSavingEnded = useCallback(
    async (why: SavingEnded) => {
      flagSavingEnded(why);
      if (why === "note") {
        // Text typed in place is sent again by the clock.
        if (editingRef.current) {
          await flagIfChangedOnDisk();
        }
        return;
      }
      if (lookAfterRefusalRef.current) {
        return;
      }
      let look: symbol;
      let now: "open" | "access" | "vault" | "unknown";
      do {
        look = Symbol("look");
        lookAfterRefusalRef.current = look;
        now = await getWriteCapabilities(vaultId).then(
          ({ enabled }) => (enabled ? "open" : "access"),
          (error) => (isVaultNotFoundError(error) ? "vault" : "unknown"),
        );
        if (
          !onScreenRef.current ||
          noteKey !== currentNoteKeyRef.current ||
          // News that came meanwhile has settled it, or says that the note
          // went, which is for the lookup to follow.
          (!accessLostRef.current && !vaultGoneRef.current)
        ) {
          return;
        }
        // Or it has not, and this answer can be older than that news.
      } while (lookAfterRefusalRef.current === null);
      if (look !== lookAfterRefusalRef.current) {
        // A later refusal looks for itself.
        return;
      }
      if (now === "access" || now === "vault") {
        if (now !== why) {
          // One reason went and the other came.
          accessLostRef.current = false;
          setAccessLost(false);
          vaultGoneRef.current = false;
          addressEmptyRef.current = false;
          setAddressEmpty(false);
          flagSavingEnded(now);
        }
      } else if (now === "unknown" && editingRef.current) {
        // Source has nothing to send; text typed in place may, once it closes.
        unansweredLookRef.current = true;
      } else {
        // When nobody could say, a save finds out, and the clock repeats it.
        saveWithVaultBack();
      }
    },
    [flagIfChangedOnDisk, flagSavingEnded, noteKey, saveWithVaultBack, vaultId],
  );
  useEffect(() => {
    if (!isEditing && unansweredLookRef.current) {
      unansweredLookRef.current = false;
      saveWithVaultBack();
    }
  }, [isEditing, saveWithVaultBack]);

  // Ctrl+S or ⌘S while writing in place saves now. The page saves by itself
  // after a pause, but the habit is older than autosave, and unhandled the
  // key opened the browser's own "Save page" box over the note (#844).
  useEffect(() => {
    if (!writeEnabled || isEditing) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        !(event.metaKey || event.ctrlKey) ||
        event.altKey ||
        event.key.toLowerCase() !== "s"
      ) {
        return;
      }
      event.preventDefault();
      autosaveRef.current?.flushNow();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [writeEnabled, isEditing]);

  const loadNoteLinks = useCallback(async () => {
    try {
      const json = await readJson<VaultQualifiedLinks>(
        `${notePath}/links`,
        "Failed loading note links",
      );
      const links = unwrapLinks(json);
      if (noteKey !== currentNoteKeyRef.current) return;
      setNoteLinks((prev) => (isNoteLinksEqual(prev, links) ? prev : links));
    } catch {
      if (noteKey !== currentNoteKeyRef.current) return;
      setNoteLinks(null);
    }
  }, [noteKey, notePath]);

  useEffect(() => {
    let cancelled = false;

    // The links read can take far longer than the note read in a large
    // Vault, so the body never waits for it (#361): the panel starts empty
    // and fills in when its read lands.
    setNoteLinks(null);
    void loadNoteLinks();
    void (async () => {
      setLoading(true);
      await loadNote(true);
      if (!cancelled) {
        setLoading(false);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [loadNote, loadNoteLinks]);

  useEffect(() => {
    // A draft write still waiting out its debounce belongs to the note just
    // left. Written now, before the next note's read lands and looks for its
    // own draft: "Open it" (#627) opens the same file, often within the
    // debounce of the last keystroke.
    writeDraftNow();
    setIsEditing(false);
    setDraftContent("");
    setEditBaseHash("");
    setDraftNotice(null);
    setDraftStale(false);
    setConflict(false);
    setConflictDisk(null);
    setNoteChangedOnDisk(false);
    setNoteMoved(false);
    setAskLeaveSource(false);
    setAddressEmpty(false);
    setAccessLost(false);
    lookAfterRefusalRef.current = null;
    unansweredLookRef.current = false;
    setEditorError(null);
    setSaving(false);
    setInlineDirty(false);
    setRecoveredDraftNotice(null);
    setRestoredCommit(null);
    setCopyGone(false);
    savedContentRef.current = null;
    sourceSaveRef.current = null;
    const left = lastWrittenDraftRef.current;
    if (left && storedCopyOf(left, left.vaultId, left.relativePath)) {
      leftDraftsRef.current.set(
        noteDraftKey(left.vaultId, left.relativePath),
        left,
      );
    }
    lastWrittenDraftRef.current = null;
    restoredDraftRef.current = null;
  }, [noteKey, writeDraftNow]);

  useEffect(() => {
    if (
      vaultRevision === null ||
      vaultRevision === lastHandledRevisionRef.current
    ) {
      return;
    }
    // The collection client publishes the revision it discovered the Vaults
    // at, which lands just after this note was read and describes the same
    // state. Adopting it without acting is what keeps a plain page load from
    // reading the note a second time and reseeding the hash the editor saves
    // against. A genuine later change reports a revision past this one.
    //
    // `null` above is "no discovery yet", never "revision 0": a server that
    // restarted and is genuinely at 0 publishes 0, takes it as the baseline
    // here, and its next change is acted on rather than eaten.
    const isBaseline = lastHandledRevisionRef.current === null;
    lastHandledRevisionRef.current = vaultRevision;
    if (isBaseline) {
      return;
    }

    // Never refetch the note out from under an open editor: doing so would move
    // the content hash the editor saves against and silently defeat the
    // optimistic-concurrency guard. Flag the change instead so the user can
    // reload deliberately.
    // D16: our own writes bump the revision twice. Refetching while the
    // document is dirty or a write is in flight would move the hash the next
    // save is made against and defeat the concurrency guard.
    // The revision counts every change in the collection, so a bump is not
    // a change to this note: another note saving, or this page's own inline
    // save a moment before Source opened, moves it too (#844). Ask what the
    // note holds now and warn only when it differs from what the editor saves
    // against. Nothing read here reaches the editor.
    if (isEditing) {
      revisionMovedWhileEditingRef.current = true;
      void flagIfChangedOnDisk();
      return;
    }

    // Our own writes bump the revision twice, so a bump arriving while a save
    // is in flight or the document is dirty is almost always ours. Flagging it
    // leaves a warning that never clears; a genuine external change is caught
    // by the next bump once things are quiet.
    if (
      inlineDirty ||
      editorFocusedRef.current ||
      autosaveStatusRef.current === "saving"
    ) {
      // Unless no write of ours can be in flight at all. `inlineDirty` is only
      // ever cleared by a save landing, so once autosave has stopped, "quiet
      // again" never arrives and the page would ignore every later revision
      // for the rest of the session (#330).
      // The bump is therefore someone else's, but not always about this
      // note: the collection's revision moves for any note in any Vault, and
      // for the stream reconnecting after a network drop, which is exactly
      // when a save has just failed. So the note itself is read and compared,
      // as the Source editor does (#844). It is flagged rather than followed:
      // the caret can be in the note, and the notice says what changed.
      // A page whose address another file took asks whether it has it back,
      // which its unsaved text waits for (#1008).
      if (noteMovedRef.current) {
        void loadNote(false, true);
      } else if (
        autosaveStatusRef.current === "error" ||
        autosaveStatusRef.current === "conflict" ||
        // Or the page says the note is gone, which this may put right.
        addressEmptyRef.current
      ) {
        void flagIfChangedOnDisk();
      }
      return;
    }

    void loadNote(false, true);
    void loadNoteLinks();
  }, [
    flagIfChangedOnDisk,
    loadNote,
    loadNoteLinks,
    vaultRevision,
    isEditing,
    inlineDirty,
  ]);

  // Text refused because the reader could only read is sent again once they
  // may write, and not at every change of the collection meanwhile. Any such
  // news also lets the next refusal, for a Vault that went too, be looked into.
  useEffect(() => {
    lookAfterRefusalRef.current = null;
    unansweredLookRef.current = false;
    if (mayWrite) {
      saveWithAccessBack();
    }
  }, [mayWrite, saveWithAccessBack, vaultRevision]);

  // No visit offers an edit of a note its reader cannot change, so one that
  // waits for the note goes where Settings lists it.
  useEffect(() => {
    // Until the next note is read, `note` is still the one left.
    const loaded = noteLoadedForRef.current === noteKey;
    if (!note || !loaded || writeEnabled || !mayOnlyRead) {
      return;
    }
    const stored = loadNoteDraft(vaultId, note.relative_path);
    if (stored && !isSameText(stored.content, note.content)) {
      holdDraft(vaultId, note.relative_path);
      setRecoveredDraftNotice(null);
    }
  }, [holdDraft, mayOnlyRead, note, noteKey, vaultId, writeEnabled]);

  // A new revision leaves a page alone while the caret is in its note. A
  // Vault that leaves the list is a reason to look all the same.
  const vaultListed = activeVault !== undefined;
  const wasListedRef = useRef(vaultListed);
  useEffect(() => {
    const left = wasListedRef.current && !vaultListed;
    wasListedRef.current = vaultListed;
    if (left && !editingRef.current && !addressEmptyRef.current) {
      void loadNote(false, true);
    }
  }, [loadNote, vaultListed]);

  // The key moves when the window crosses 920px (a tablet rotating), and the
  // fold follows the key's own stored answer rather than carrying the other
  // width's across. Persisting happens on the toggle alone, so the move
  // itself never writes.
  useEffect(() => {
    setPropertiesCollapsed(safeGetItem(propertiesCollapsedKey) !== "0");
  }, [propertiesCollapsedKey]);
  const togglePropertiesCollapsed = useCallback(() => {
    setPropertiesCollapsed((prev) => {
      safeSetItem(propertiesCollapsedKey, prev ? "0" : "1");
      return !prev;
    });
  }, [propertiesCollapsedKey]);

  const startEditing = useCallback(() => {
    if (!writeEnabled || !note || isEditing) {
      return;
    }

    // Text typed in place and not saved yet is newer than any draft: its own
    // is written after a pause, and can still hold less of it (#990).
    const storedDraft = inlineDirty
      ? null
      : loadNoteDraft(vaultId, note.relative_path);
    if (storedDraft && !isSameText(storedDraft.content, note.content)) {
      // This visit's own from here on, as its text is.
      lastWrittenDraftRef.current = storedDraft;
      restoredDraftRef.current = storedDraft;
      setCopyGone(false);
      const stale = storedDraft.baseContentHash !== note.content_hash;
      setDraftContent(storedDraft.content);
      // Save against the version the draft was actually based on. If the note
      // moved on disk since, the server will reject the save (409) and the user
      // is prompted to reload rather than silently overwriting newer content.
      setEditBaseHash(storedDraft.baseContentHash);
      setDraftStale(stale);
      setDraftNotice(
        stale
          ? "Restored an earlier draft based on a previous version of this note. Reload the latest version before saving to avoid overwriting newer changes."
          : "Restored your unsaved draft for this note.",
      );
    } else {
      setDraftContent(note.content);
      setEditBaseHash(note.content_hash);
      setDraftStale(false);
      setDraftNotice(null);
    }
    setConflict(false);
    setNoteChangedOnDisk(false);
    setEditorError(null);
    setSaving(false);
    setIsEditing(true);
  }, [inlineDirty, isEditing, note, vaultId, writeEnabled]);

  useEffect(() => {
    if (editRequestId === lastEditRequestIdRef.current) {
      return;
    }

    lastEditRequestIdRef.current = editRequestId;
    // The live editor keeps its own text until it loses focus; source mode
    // opening over it would show the version without that text (#530).
    if (editorFocusedRef.current) {
      return;
    }
    startEditing();
  }, [editRequestId, startEditing]);

  // A recovered draft (#151): Settings already seeded this note's ordinary
  // draft slot and navigated here with the content unsaved. Open the editor
  // the same way the Edit button would, then drop the marker so a refresh
  // does not reopen it.
  useEffect(() => {
    if (!note || isEditing) {
      return;
    }
    const queryParams = new URLSearchParams(location.search);
    if (queryParams.get("restoreEdit") !== "1") {
      return;
    }
    queryParams.delete("restoreEdit");
    const suffix = queryParams.toString();
    navigate(`${location.pathname}${suffix ? `?${suffix}` : ""}`, {
      replace: true,
    });
    startEditing();
  }, [
    note,
    isEditing,
    location.pathname,
    location.search,
    navigate,
    startEditing,
  ]);

  useEffect(() => {
    if (!isEditing || !note) {
      return;
    }

    scheduleDraftWrite(draftContent);
  }, [draftContent, isEditing, note, scheduleDraftWrite]);

  const parsed = useMemo(() => parseFrontmatter(note?.content ?? ""), [note]);

  // A note ends where its text ends — until someone navigates it by heading.
  // Reaching a heading near the end means scrolling past the end, so the first
  // jump adds the trailing space that makes that possible, and it stays for as
  // long as the reader is on this note. It cannot be transient: dropping the
  // space again would clamp the scroll and pull the heading straight back down.
  const [tailArmed, setTailArmed] = useState(false);
  useEffect(() => {
    setTailArmed(false);
  }, [note?.slug]);

  useImperativeHandle(
    placeRef,
    () => ({
      read: () => {
        const place =
          noteLoadedForRef.current === currentNoteKeyRef.current
            ? liveEditorRef.current?.place()
            : null;
        return place ? { ...place, tail: tailArmed } : null;
      },
      returnTo: (place) => {
        // The page can still hold the note that was left.
        if (noteLoadedForRef.current !== currentNoteKeyRef.current) {
          return error ? "no-editor" : "loading";
        }
        if (!liveEditorRef.current) {
          return "no-editor";
        }
        if (place.tail) {
          setTailArmed(true);
        }
        liveEditorRef.current.returnTo(place);
        return "there";
      },
    }),
    [error, tailArmed],
  );

  // `note` can still be the one read for the address just left, which would
  // go out under this address's Vault (#871).
  useEffect(() => {
    if (!note || noteLoadedForRef.current !== noteKey) {
      onActiveNoteChange(null);
      return;
    }

    onActiveNoteChange({
      vaultId,
      title: note.title,
      slug: note.slug,
      relativePath: note.relative_path,
      exportContent: stripVaultNoteLinks(
        parsed.body,
        readNoteSpans(parsed.body).shownAsWritten,
      ),
      contentHash: note.content_hash,
    });
  }, [note, noteKey, onActiveNoteChange, parsed.body, vaultId]);

  // What a reader sees of the body: comments hidden (#573), lines kept, so
  // every rendered block still maps to its line in the file.
  const visibleBody = useMemo(() => hideComments(parsed.body), [parsed.body]);
  const noteRelativePath = note?.relative_path ?? "";
  const {
    resolved: markdown,
    resolvedFor,
    assets,
    revision: linksRevision,
  } = useResolvedWikilinks(vaultId, visibleBody, noteRelativePath);
  // The live editor's wikilinks, resolved by the server through the reading
  // view's cache, one request per pass of links coming into view (#544).
  const resolveNoteLink = useMemo(
    () =>
      createNoteLinkResolver((targets) =>
        resolveNoteTargets(vaultId, noteRelativePath, targets),
      ),
    [vaultId, noteRelativePath],
  );
  // While resolution is in flight the rendered tree still describes the
  // previous document, so every block range on screen is stale (D28).
  const settling = resolvedFor !== visibleBody;
  const searchQuery = useMemo(
    () => normalizeSearchQuery(new URLSearchParams(location.search).get("q")),
    [location.search],
  );
  const matchHeading = useMemo(
    () => new URLSearchParams(location.search).get("m"),
    [location.search],
  );
  const inlineEditingEnabled = writeEnabled && !isEditing && !!note;
  const liveEditingEnabled = inlineEditingEnabled && !readingView;
  // The editor owns its text until blur. Keep only the outline of that
  // text here, and discard it when the underlying note changes.
  const [draftOutline, setDraftOutline] = useState<{
    key: string;
    base: string;
    headings: NoteHeading[];
    hidden: number | undefined;
  }>();
  const draft =
    liveEditingEnabled &&
    draftOutline?.key === noteKey &&
    draftOutline.base === visibleBody
      ? draftOutline
      : undefined;
  const tocHeadings = useMemo(
    () => draft?.headings ?? extractMarkdownHeadings(visibleBody),
    [visibleBody, draft],
  );
  headingLinesRef.current = new Map(
    tocHeadings.map(({ id, sourceLine }) => [id, sourceLine]),
  );
  // A note that opens with `# <its own title>` says the title twice (#530):
  // once in the page's title block and once as its first heading. That
  // heading stays in the file and in the DOM (line-addressed editing) but is
  // neither drawn nor listed. Only the first heading qualifies, and only
  // when nothing but blank lines precede it.
  const hiddenHeadingLine = useMemo(
    () =>
      draft
        ? draft.hidden
        : duplicateTitleHeadingLine(visibleBody, tocHeadings, note?.title),
    [visibleBody, tocHeadings, note?.title, draft],
  );
  const visibleHeadings = useMemo(
    () =>
      hiddenHeadingLine === undefined
        ? tocHeadings
        : tocHeadings.filter((h) => h.sourceLine !== hiddenHeadingLine),
    [tocHeadings, hiddenHeadingLine],
  );
  useEffect(() => {
    onHeadingsChange?.(note ? visibleHeadings : []);
  }, [note, visibleHeadings, onHeadingsChange]);
  useEffect(() => () => onHeadingsChange?.([]), [onHeadingsChange]);
  const rehypePlugins = useMemo(
    () => [rehypeKatex, createSearchHighlightPlugin(searchQuery)],
    [searchQuery],
  );
  const headingIdsBySourceLine = useMemo(
    () => new Map(tocHeadings.map(({ sourceLine, id }) => [sourceLine, id])),
    [tocHeadings],
  );
  // Properties and the live editor both save through autosave; the editor
  // itself is the body unless the reader asked for the rendered page.
  const { currentHeading, markJump } = useCurrentHeading(
    visibleHeadings,
    settling ? null : readingBody,
    liveEditorRef,
    liveEditingEnabled,
    noteKey,
  );
  // The space has to be in the DOM before the scroll, or the jump clamps short.
  // In the editor a heading is a line, not an element, so the editor scrolls.
  const jumpToHeadingWithTail = useCallback(
    (id: string) => {
      setTailArmed(true);
      window.requestAnimationFrame(() => {
        const line = headingLinesRef.current.get(id);
        markJump(line);
        if (liveEditorRef.current && line !== undefined) {
          liveEditorRef.current.scrollToLine(line);
        } else {
          jumpToHeading(id);
        }
      });
    },
    [markJump],
  );

  useLayoutEffect(() => {
    onCurrentHeadingChange?.(currentHeading);
  }, [currentHeading, onCurrentHeadingChange]);
  useLayoutEffect(
    () => () => onCurrentHeadingChange?.(undefined),
    [onCurrentHeadingChange],
  );
  const renderedMarkdown = markdown;

  // Evaluated for the reading view and the live editor alike, since both
  // draw the tables (#544); not while source mode holds the body, where the
  // definition shows as code.
  const savedQueries = useSavedQueries(
    notePath,
    note?.content,
    note?.content_hash,
    vaultRevision,
    !isEditing,
  );

  // Where this note's embeds start counting depth and cycles from (#699).
  const embedScope = useMemo(
    () => ({
      vaultId,
      // The note's own slug, which a resolved embed of it names, not the
      // address, which can be another spelling of it.
      chain: [note?.slug ?? slug],
      revision: vaultRevision,
    }),
    [vaultId, slug, note?.slug, vaultRevision],
  );

  const markdownComponents = useMemo(
    () =>
      createNoteMarkdownComponents(
        vaultId,
        note?.relative_path ?? "",
        headingIdsBySourceLine,
        { hiddenHeadingLine },
      ),
    [vaultId, note?.relative_path, headingIdsBySourceLine, hiddenHeadingLine],
  );

  // The document differs from the one on disk, from this keystroke on. Read
  // by the revision guard, which must not refetch over unsaved text, and by
  // the reload hold.
  const markDirty = () => {
    editVersionRef.current += 1;
    if (note && !inlineDirty) {
      setEditBaseHash(note.content_hash);
      setInlineDirty(true);
    }
  };

  const handleInlineChange = (nextContent: string, sendNow = true) => {
    if (!note) {
      return;
    }
    // Readable before React re-renders. A commit made inside an async handler
    // has to be visible to the rest of that handler, which still holds the
    // document this render closed over.
    latestContentRef.current = nextContent;
    markDirty();
    // The user has moved past the restored document, so replaying it would
    // write back text they have already edited.
    setRestoredCommit(null);
    setDraftContent(nextContent);
    setNote((prev) => (prev ? { ...prev, content: nextContent } : prev));
    // Before the write, not after it: the draft is what covers the write
    // failing, being refused, or never being attempted.
    scheduleDraftWrite(nextContent);
    if (sendNow) {
      autosaveRef.current?.commit(nextContent);
    } else {
      autosaveRef.current?.touch(nextContent);
    }
  };

  // A save started while the page is going away has to outlive the page, which
  // an ordinary fetch does not: it is cancelled with the document (#330). The
  // draft is written first and synchronously, because the send can still be
  // refused and nothing it reports can reach a page that is already gone.
  // Hiding a tab is not the same as closing it, so the outcome is returned
  // rather than dropped: autosave books it exactly like an ordinary save, and
  // a page that comes back has a current hash instead of conflicting on the
  // next keystroke. A page that is really gone never sees it resolve, which is
  // what the draft above covers.
  /** The notice a refused save raises, shown only while the note it was for is
   * still open: a late refusal for the note just left is not this one's (#658),
   * though its text may have no other way back than Settings (#974).
   * Same defense-in-depth backstop as every other write path (#152): autosave
   * stops either way, but a demo refusal must show the app's one sentence, not
   * the generic "could not reach the vault" banner. */
  const refuseSaveFor = useCallback(
    (sentFor: string, error: unknown) => {
      const left =
        !onScreenRef.current || sentFor !== currentNoteKeyRef.current;
      const why = savingEndedBy(error);
      if (
        left &&
        (why || isNoteMovedError(error)) &&
        openPathAtRender !== undefined
      ) {
        void holdDraftIfGone(vaultId, openPathAtRender, slug);
        return;
      }
      if (left) {
        return;
      }
      if (why) {
        void handleSavingEnded(why);
        return;
      }
      if (onDemoRefusal?.(error)) {
        setAutosaveDemoRefusal(true);
      } else if (isNoteMovedError(error)) {
        setNoteMoved(true);
      }
    },
    [
      handleSavingEnded,
      holdDraftIfGone,
      onDemoRefusal,
      openPathAtRender,
      slug,
      vaultId,
    ],
  );

  const flushSave = useCallback(
    async (content: string, expectedHash: string) => {
      const sentFor = noteKey;
      if (sentFor === currentNoteKeyRef.current) {
        forgetSavedContent(content);
      }
      writeDraftNow(content);
      const keepalive =
        new TextEncoder().encode(content).length < KEEPALIVE_BODY_LIMIT_BYTES;
      try {
        const outcome = await saveNoteText(
          vaultId,
          slug,
          content,
          expectedHash,
          {
            keepalive,
            expectedRelativePath: openPathAtRender,
          },
        );
        if (sentFor === currentNoteKeyRef.current) {
          savedContentRef.current = { content, hash: outcome.content_hash };
        }
        return outcome;
      } catch (error) {
        refuseSaveFor(sentFor, error);
        throw error;
      }
    },
    [
      forgetSavedContent,
      openPathAtRender,
      refuseSaveFor,
      slug,
      vaultId,
      writeDraftNow,
      noteKey,
    ],
  );

  // Once the slug names another note nothing is sent by it; the text stays
  // in the editor and in the draft filed under this note's path (#627).
  const autosaveEnabled = inlineEditingEnabled && !noteMoved;
  const autosave = useNoteAutosave({
    // Each note gets its own autosave: a reply for the note just left never
    // moves this one's hash or stops its saving (#658).
    noteKey,
    noteId,
    saves: noteSaves,
    baseHash: note?.content_hash ?? "",
    enabled: autosaveEnabled,
    save: async (nextContent, expectedHash) => {
      const sentFor = noteKey;
      if (sentFor === currentNoteKeyRef.current) {
        forgetSavedContent(nextContent);
      }
      try {
        const outcome = await saveNoteText(
          vaultId,
          slug,
          nextContent,
          expectedHash,
          { expectedRelativePath: openPathAtRender },
        );
        if (sentFor === currentNoteKeyRef.current) {
          savedContentRef.current = {
            content: nextContent,
            hash: outcome.content_hash,
          };
        }
        return outcome;
      } catch (error) {
        refuseSaveFor(sentFor, error);
        throw error;
      }
    },
    flushSave,
    onSaved: (result, savedContent, sentAgainst) => {
      // Captured with this render, so a reply landing after the user opened
      // another note still names the note it was for (#658).
      const savedFor = noteKey;
      const sameVisit = savedFor === currentNoteKeyRef.current;
      const stillOpen = sameVisit && onScreenRef.current;
      if (stillOpen) {
        // Also reached for a save an earlier visit sent and this one took
        // over (#803), which its own `save` never saw.
        savedContentRef.current = {
          content: savedContent,
          hash: result.content_hash,
        };
        setNote((prev) =>
          prev && result.content_hash
            ? { ...prev, content_hash: result.content_hash }
            : prev,
        );
        const savedHash = result.content_hash;
        if (savedHash) {
          // What Source saves against, now or once opened by Review. Only
          // over the version this save replaced: Source can hold text based
          // on another one, which must still be refused (#990).
          setEditBaseHash((base) => (base === sentAgainst ? savedHash : base));
        }
        setInlineDirty(latestContentRef.current !== savedContent);
        setAddressEmpty(false);
        if (!editingRef.current) {
          // What changed was this text, saved by another tab (#1010).
          setNoteChangedOnDisk(false);
        }
      }
      // The vault holds this text now, so the local copy has nothing left to
      // rescue. A debounced write scheduled since carries newer text and
      // legitimately recreates it a moment later; one carrying the text that
      // was just saved is skipped by `writeDraftNow` instead of resurrecting
      // this key against a hash that has already moved.
      // Cleared for the file the server wrote, which a reply landing after
      // navigation still names correctly (#627).
      if (result.relative_path) {
        // A background reply can match the text of a different draft (#940).
        const stored = loadNoteDraft(vaultId, result.relative_path);
        if (
          stillOpen ||
          !stored ||
          (stored.baseContentHash === sentAgainst &&
            stored.writer?.tab === writer.tab &&
            stored.writer.visit === writer.visit)
        ) {
          clearNoteDraft(vaultId, result.relative_path, savedContent, writer);
        } else {
          dropMovedCopy(vaultId, result.relative_path, writer, savedContent);
        }
        // Typing that continued during this save is based on our own write,
        // not a displaced edit from another visit. Advance that local copy's
        // base too, without archiving an ordinary intermediate keystroke.
        if (result.content_hash) {
          const pending = draftPendingRef.current;
          if (
            stillOpen &&
            pending?.target.vaultId === vaultId &&
            pending.target.relativePath === result.relative_path &&
            pending.target.baseContentHash === sentAgainst
          ) {
            pending.target = {
              ...pending.target,
              baseContentHash: result.content_hash,
            };
          }
          // A reply for the note just left finds that visit's last copy
          // among the left ones, and moves it only when it was based on
          // the hash this save replaced (#695).
          const leftKey = noteDraftKey(vaultId, result.relative_path);
          const draft = storedCopyOf(
            sameVisit
              ? lastWrittenDraftRef.current
              : leftDraftsRef.current.get(leftKey),
            vaultId,
            result.relative_path,
          );
          leftDraftsRef.current.delete(leftKey);
          if (stillOpen && newestText() === savedContent) {
            dropOwnDraft(vaultId, result.relative_path, writer);
          } else if (draft?.baseContentHash === sentAgainst) {
            saveNoteDraft(vaultId, result.relative_path, {
              ...draft,
              baseContentHash: result.content_hash,
            });
          }
        }
      }
    },
  });

  useEffect(() => {
    autosaveRef.current = autosave;
    autosaveStatusRef.current = autosave.status;
  }, [autosave]);

  // Where the caret was in Source when it was saved, as a line of the note
  // body. The page came back at the top of the note after every save, however
  // far down the edit was (#844).
  const returnToLineRef = useRef<number | null>(null);
  useEffect(() => {
    if (isEditing || returnToLineRef.current === null) {
      return;
    }
    const line = returnToLineRef.current;
    let tries = 0;
    const id = window.setInterval(() => {
      tries += 1;
      const editor = liveEditorRef.current;
      if (editor) {
        returnToLineRef.current = null;
        editor.scrollToLine(line);
      }
      if (editor || tries >= 20) {
        returnToLineRef.current = null;
        window.clearInterval(id);
      }
    }, 50);
    return () => window.clearInterval(id);
  }, [isEditing]);

  // A note created a moment ago opens with the caret in it. It used to open
  // with nothing focused: typing went nowhere, and an "e" opened Source
  // (#844). Once per note, so coming Back to it later does not grab focus.
  // The marker is remembered here because the hand-off effect above wipes
  // the history entry's state as soon as the page holds its note.
  // Named by address, not by `noteKey`: that one counts visits, and wiping
  // the state is a visit.
  const createdAddress = `${vaultId}:${slug}`;
  const createdNoteKeyRef = useRef<string | null>(null);
  if ((location.state as { created?: boolean } | null)?.created === true) {
    createdNoteKeyRef.current = createdAddress;
  }
  const noteLoaded = note !== null;
  useEffect(() => {
    if (
      createdNoteKeyRef.current !== createdAddress ||
      !noteLoaded ||
      !liveEditingEnabled
    ) {
      return;
    }
    // The editor is loaded on demand and settles over a few frames, and a
    // focus given too early does not hold: ask until the caret is in it, for
    // two seconds at most, then leave the focus where it is.
    let tries = 0;
    const id = window.setInterval(() => {
      tries += 1;
      const held = document.activeElement?.closest(".live-editor") != null;
      if (held || tries >= 40) {
        createdNoteKeyRef.current = null;
        window.clearInterval(id);
        return;
      }
      liveEditorRef.current?.focus();
    }, 50);
    return () => window.clearInterval(id);
  }, [noteLoaded, liveEditingEnabled, createdAddress]);

  // The connection is back: send the edit that could not reach the server.
  // The page used to stay on "Not saving" until the next keystroke (#844). A
  // conflict is not retried, since that one waits for the reader's choice.
  // Nor is one for a note that is gone, which can only be refused again; it is
  // sent when the note comes back (`flagIfChangedOnDisk`).
  const emptyLookup = vaultClosed
    ? "gone"
    : addressEmpty && !noteMoved
      ? movedLookup.kind
      : null;
  const goneSentence = !vaultClosed
    ? "This note is no longer in the Vault."
    : accessEnded
      ? "You can only read this Vault now."
      : "This Vault is no longer shared with you, or it was disconnected.";
  const resendIsPointless = emptyLookup !== null && emptyLookup !== "unknown";
  const autosaveCanRetry =
    autosave.status === "error" &&
    !autosaveDemoRefusal &&
    !isEditing &&
    !noteMoved &&
    !resendIsPointless;
  //
  // It is also sent again a few times by the clock, further apart each time:
  // a server that restarted never makes the browser say "online", and the
  // page sat on "Not saving" for good. Five tries, about three minutes, then
  // the notice's Try again is the way; a save the server refuses every time
  // should not fill its log all day. The count starts over once a save lands.
  const autosaveRetriesRef = useRef(0);
  useEffect(() => {
    if (autosave.status === "saved") {
      autosaveRetriesRef.current = 0;
    }
  }, [autosave.status]);
  const retryAutosave = useCallback(() => {
    autosaveRef.current?.retry(latestContentRef.current);
  }, []);
  useEffect(() => {
    if (!autosaveCanRetry) {
      return;
    }
    window.addEventListener("online", retryAutosave);
    // The same for a save that was refused because the sign-in had ended.
    const stopListening = onSignedInAgain(retryAutosave);
    const delay = AUTOSAVE_RETRY_DELAYS_MS[autosaveRetriesRef.current];
    const id =
      delay === undefined
        ? null
        : window.setTimeout(() => {
            autosaveRetriesRef.current += 1;
            retryAutosave();
          }, delay);
    return () => {
      window.removeEventListener("online", retryAutosave);
      stopListening();
      if (id !== null) {
        window.clearTimeout(id);
      }
    };
  }, [autosaveCanRetry, retryAutosave]);

  // The slug names another file, but that alone does not say whose move it
  // was (#627), so the server is asked who is at the opened path now.
  // `taken`: another slug is there, so the slug changed hands and the notice
  // offers that slug. `gone`: nobody is there, or the path matched only
  // loosely (case, Unicode form) under this very slug. The note moved or was
  // renamed outside this page, or it was deleted and a namesake inherited
  // the slug; nothing tells those apart, so the notice asks before the
  // address is opened afresh. `unknown`: the server could not be asked.
  //
  // Asked too when the slug names nothing (#974). A note keeps its path when
  // the namesake that gave it its slug goes, so `taken` offers its new slug
  // there as well. `gone` is a note no longer in the Vault. The slug itself in
  // the answer means the note is just back, so saving may be tried again.
  const handoffTriedRef = useRef<NoteMovedHere | null>(null);
  useEffect(() => {
    if (
      (!noteMoved && !addressEmpty) ||
      vaultClosed ||
      openPathAtRender === undefined
    ) {
      setMovedLookup({ kind: "pending" });
      return;
    }
    let cancelled = false;
    void (async () => {
      // This app's own Move landed after the refresh that flagged it: the
      // refresh accepts the file it names (`ownNoteOrMoved`). Tried once, so
      // a hand-off that does not match falls through to the lookup.
      if (
        noteMoved &&
        movedHere?.movedFrom === openPathAtRender &&
        handoffTriedRef.current !== movedHere
      ) {
        handoffTriedRef.current = movedHere;
        if ((await loadNote(false)) || cancelled) {
          return;
        }
      }
      const found = await findNoteAtPath(vaultId, openPathAtRender);
      if (cancelled) {
        return;
      }
      if (found === undefined || (!noteMoved && found === slug)) {
        setMovedLookup({ kind: "unknown" });
        if (found === slug && editingRef.current) {
          // Back at its own address. Text typed in place is sent by the clock.
          void flagIfChangedOnDisk();
        }
      } else if (found === null || found === slug) {
        setMovedLookup({ kind: "gone" });
        if (found === slug) {
          // Perhaps it came back: a read naming the opened path clears this.
          void loadNote(false);
        }
      } else {
        setMovedLookup({ kind: "taken", slug: found });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [
    noteMoved,
    addressEmpty,
    vaultClosed,
    openPathAtRender,
    movedHere,
    vaultId,
    slug,
    loadNote,
    flagIfChangedOnDisk,
    lookupAttempt,
  ]);

  // The note whose text no page will look for once this one is left: its
  // address names nothing, or another file, and no new address is known.
  // It stays on the note left while the page holds it, as the draft's target.
  const strandedRef = useRef<{
    vaultId: string;
    relativePath: string;
    slug: string;
    /** What Source holds, or null when text typed in place waits too. */
    sourceText: string | null;
    /** The server has not said yet whether it has a new address. */
    asking: boolean;
  } | null>(null);
  if (openPathAtRender !== undefined) {
    strandedRef.current =
      (inlineDirty || isEditing) &&
      (noteMoved || addressEmpty || accessEnded) &&
      (vaultClosed || movedLookup.kind !== "taken")
        ? {
            vaultId,
            relativePath: openPathAtRender,
            slug,
            sourceText: inlineDirty ? null : draftContent,
            asking: movedLookup.kind === "pending" && !vaultClosed,
          }
        : null;
  }
  useEffect(() => {
    const leave = (closing: boolean) => {
      const stranded = strandedRef.current;
      // By the rule the draft is written by: text put back after a save nobody
      // answered has one too (#1006).
      if (
        !stranded ||
        (stranded.sourceText !== null && vaultHolds(stranded.sourceText))
      ) {
        return;
      }
      writeDraftNow();
      const { vaultId, relativePath, slug, asking } = stranded;
      // A page that closes hears no answer.
      if (asking && !closing) {
        void holdDraftIfGone(vaultId, relativePath, slug);
      } else {
        holdDraft(vaultId, relativePath);
      }
    };
    const onPageHide = () => leave(true);
    window.addEventListener("pagehide", onPageHide);
    return () => {
      window.removeEventListener("pagehide", onPageHide);
      // The page loads again next when it is somebody else's by now (#1062).
      leave(isSomeoneElseSignedIn());
    };
  }, [noteKey, holdDraft, holdDraftIfGone, vaultHolds, writeDraftNow]);

  // The hand-off is spent once the page holds the note it names, and stale
  // once the page holds a note it does not mention; either way it leaves the
  // history entry, so going back to it later cannot vouch for another file.
  useEffect(() => {
    if (
      movedHere &&
      openPathAtRender !== undefined &&
      openPathAtRender !== movedHere.movedFrom
    ) {
      navigate(`${location.pathname}${location.search}${location.hash}`, {
        replace: true,
        state: null,
      });
    }
  }, [
    movedHere,
    openPathAtRender,
    navigate,
    location.pathname,
    location.search,
    location.hash,
  ]);

  /** The "gone" notice's button: whatever this address names now is opened
   * as a fresh visit. The unsaved edit for the file this page opened goes to
   * Settings' held drafts first, since no page will look for it under that
   * path again. */
  const openAddressAfresh = () => {
    writeDraftNow();
    autosave.discard();
    if (openPathAtRender !== undefined) {
      holdNoteDraft(vaultId, openPathAtRender);
    }
    freshOpensByAddress.set(
      address,
      (freshOpensByAddress.get(address) ?? 0) + 1,
    );
    // The new visit is also what renders the new `noteId`.
    setVisit((current) => current + 1);
  };

  // "Create and open" on a note named like the one on screen: the new note
  // takes this address and the open one moves to another, so the page kept
  // showing the old note under a notice that the address had changed hands,
  // and the note just created was never shown (#844). An arrival that says
  // "created" at the address already open is a fresh visit of that address,
  // and so is one that says "restored": Undo gives a deleted note its address
  // back from a namesake that took it (#848).
  const arrivedAtAddressRef = useRef<string | null>(null);
  const arrival = location.state as {
    created?: boolean;
    restored?: boolean;
  } | null;
  const arrivalIsFresh =
    arrival?.created === true || arrival?.restored === true;
  useEffect(() => {
    const sameAddress = arrivedAtAddressRef.current === address;
    arrivedAtAddressRef.current = address;
    if (arrivalIsFresh && sameAddress) {
      openAddressAfresh();
    }
    // One run per history entry: the rest is read as it stood on arrival.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [location.key]);

  // A refused save stopped autosave. When the page has its note back under
  // this slug, saving carries on from the version the page is based on, and
  // text typed in place meanwhile is sent, once the page can write in place.
  const resumeOwedRef = useRef(false);
  useEffect(() => {
    if (noteMoved) {
      resumeOwedRef.current = true;
      return;
    }
    const unsaved = autosaveRef.current?.hasUnsaved() ?? false;
    if (resumeOwedRef.current && unsaved && !inlineEditingEnabled) {
      return;
    }
    // Source's own Save has set saving going again, and says "Saved".
    if (
      resumeOwedRef.current &&
      note &&
      (unsaved || autosaveStatusRef.current !== "saved")
    ) {
      autosaveRef.current?.resume(note.content_hash);
      if (unsaved) {
        autosaveRef.current?.commit(latestContentRef.current);
      }
    }
    resumeOwedRef.current = false;
  }, [noteMoved, note, inlineEditingEnabled]);

  // Text handed to autosave while it was off waits there, as what was typed
  // before Source opened can (#1071). After the effect above, which sends it
  // itself where the address was another note's.
  useEffect(() => {
    if (autosaveEnabled) {
      autosaveRef.current?.flushNow();
    }
  }, [autosaveEnabled]);

  // Hold off the service worker's own reload while an edit is in the air
  // (#330). A nightly build activates and reloads the page with no prompt, and
  // the trigger for pulling it — coming back to the tab — is exactly the
  // moment the editor is sitting there with unsaved text. The draft now
  // survives that reload, but not causing it is better than recovering from
  // it. The hold is released the moment the save lands, the editor loses
  // focus, or this note is left. The source editor holds for as long as it is open: its text
  // reaches the draft on a debounce, so a reload mid-typing still costs the
  // last few keystrokes (#332).
  const reloadHeld =
    writeEnabled &&
    (isEditing ||
      inlineDirty ||
      editorFocused ||
      autosave.status === "saving" ||
      saving);
  // The note's title while text of it is not in the Vault. The caret alone, or
  // Source with nothing changed, holds the reload and has nothing to keep.
  const unsavedIn =
    note &&
    (inlineDirty ||
      autosave.status === "saving" ||
      saving ||
      (isEditing && !isSameText(draftContent, note.content)))
      ? note.title
      : null;
  // Another tab can sign somebody else in while it waits.
  const hasUnsaved = unsavedIn !== null;
  const unsavedBy = useMemo(
    () => (hasUnsaved ? lastSignedInAs() : null),
    [hasUnsaved],
  );
  const savesItself =
    !isEditing &&
    !noteMoved &&
    !resendIsPointless &&
    !autosaveDemoRefusal &&
    autosave.status !== "conflict";
  // Released in an effect of its own: a hold that only changes must not let go
  // in between, or a reload that waits for it runs.
  useEffect(() => {
    holdAppReload(
      `note:${noteKey}`,
      reloadHeld,
      unsavedIn === null
        ? null
        : { note: unsavedIn, person: unsavedBy, savesItself },
    );
  }, [noteKey, reloadHeld, unsavedIn, unsavedBy, savesItself]);
  useEffect(() => () => holdAppReload(`note:${noteKey}`, false), [noteKey]);

  useEffect(() => {
    latestContentRef.current = note?.content ?? "";
  }, [note?.content]);

  // Crash recovery for the inline write surface (#330). Source mode reads its
  // draft when the editor opens; the inline editor is always open, so its only
  // entry point is the note landing. A draft that still names the hash now on
  // disk is the write that was interrupted, so it is put back into the body and
  // handed to autosave to finish. One that names an older hash is not safe to
  // replay — the note moved underneath it — so the body is left alone and the
  // user is pointed at source mode, which already knows how to show a stale
  // draft against the current version.
  const draftRecoveredForRef = useRef<string | null>(null);
  useEffect(() => {
    if (!note || !writeEnabled || isEditing) {
      return;
    }
    // The route reuses this page, so the first render under a new key still
    // holds the previous note. Checked against that one, a draft for the same
    // file (as when "Open it" follows a note to its new slug, #627) looked
    // already applied and was never offered again.
    if (noteLoadedForRef.current !== noteKey) {
      return;
    }
    if (draftRecoveredForRef.current === noteKey) {
      return;
    }
    // Held-draft recovery (#151) is already opening source mode with this same
    // draft; recovering it here too would fight that flow for the body.
    if (new URLSearchParams(location.search).get("restoreEdit") === "1") {
      return;
    }
    draftRecoveredForRef.current = noteKey;

    const stored = loadNoteDraft(vaultId, note.relative_path);
    if (!stored || isSameText(stored.content, note.content)) {
      // A save landed with no page left to hear it, or an earlier version kept
      // unchanged text: the next change to the note would make an edit of it.
      if (stored && vaultHolds(stored.content)) {
        clearNoteDraft(vaultId, note.relative_path, stored.content);
      }
      return;
    }
    if (stored.baseContentHash !== note.content_hash) {
      setRecoveredDraftNotice(OLDER_EDIT_HELD);
      return;
    }

    // This visit's own from here on, as its text is (#990).
    lastWrittenDraftRef.current = stored;
    restoredDraftRef.current = stored;
    latestContentRef.current = stored.content;
    // An edit like any other to a read still out: autosave takes the text
    // only a render later, and may have saved it by the time that answers
    // (#1008).
    editVersionRef.current += 1;
    setEditBaseHash(stored.baseContentHash);
    setInlineDirty(true);
    setDraftContent(stored.content);
    // With the hash it is an edit of: a newer version can have landed since
    // this render, and saved against that one the text would erase it.
    setNote((prev) =>
      prev
        ? {
            ...prev,
            content: stored.content,
            content_hash: stored.baseContentHash,
          }
        : prev,
    );
    setRecoveredDraftNotice(
      "Restored an edit that had not reached the vault yet.",
    );
    // Not committed here: on the commit the note lands, wikilink resolution has
    // not settled, so inline editing — and with it autosave — is still off and
    // the write would be swallowed. Handed to the effect below, which fires as
    // soon as autosave can actually take it.
    setRestoredCommit(stored.content);
  }, [
    isEditing,
    location.search,
    note,
    noteKey,
    vaultHolds,
    vaultId,
    writeEnabled,
  ]);

  // Said until another tab takes the last draft of the note away (#1010).
  const olderEditHeld = recoveredDraftNotice === OLDER_EDIT_HELD;
  useEffect(() => {
    if (!olderEditHeld) {
      return;
    }
    const onStorage = () => {
      const path = openPathRef.current;
      if (path !== null && !loadNoteDraft(vaultId, path)) {
        setRecoveredDraftNotice(null);
      }
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [olderEditHeld, vaultId]);

  // Finish the interrupted write once autosave is in a position to make it. A
  // restored edit that never gets this far is not lost: the draft it came from
  // is still on disk, and the notice above says the vault does not have it.
  useEffect(() => {
    if (restoredCommit === null || !inlineEditingEnabled) {
      return;
    }
    setRestoredCommit(null);
    autosaveRef.current?.commitRestored(restoredCommit);
  }, [restoredCommit, inlineEditingEnabled]);

  // Text typed into the live editor has no other home in React state, so it is
  // flushed to the vault after an idle pause and on the way out of the page
  // rather than waiting for blur, and written to the local draft on the same
  // schedule, which is what survives the vault refusing it (#330).
  const handleInProgressChange = (nextContent: string) => {
    latestContentRef.current = nextContent;
    scheduleDraftWrite(nextContent);
    autosaveRef.current?.touch(nextContent);
  };

  // The editor holds the body alone; the frontmatter above it is whatever the
  // properties grid has made of it since.
  const handleEditorChange = (body: string) => {
    markDirty();
    handleInProgressChange(composeContent(latestContentRef.current, body));
    const text = hideComments(body);
    const headings = extractMarkdownHeadings(text);
    const hidden = duplicateTitleHeadingLine(text, headings, note?.title);
    if (
      hidden !== hiddenHeadingLine ||
      headings.length !== tocHeadings.length ||
      headings.some(
        (h, i) =>
          h.sourceLine !== tocHeadings[i].sourceLine ||
          h.level !== tocHeadings[i].level ||
          h.text !== tocHeadings[i].text,
      )
    ) {
      setDraftOutline({ key: noteKey, base: visibleBody, headings, hidden });
    }
  };
  const handleEditorCommit = (body: string) => {
    setDraftOutline(undefined);
    const whole = composeContent(latestContentRef.current, body);
    // The editor hands its text over on losing focus, also when a pause has
    // saved it by then. Sent again after access ended, it would be refused and
    // kept as an edit nobody made (#1039).
    if (
      whole === latestContentRef.current &&
      !autosaveRef.current?.hasUnsaved()
    ) {
      setNote((prev) => (prev ? { ...prev, content: whole } : prev));
      return;
    }
    handleInlineChange(whole);
  };
  // The body is the editor's newest: `note` lags behind text that reached the
  // body while a property's field was open, such as a late upload's embed.
  // A field handed over on a page that may be closing waits like typed text,
  // which is what the send that outlives the page picks up (#974).
  const handlePropertiesChange = (nextContent: string, fieldOpen: boolean) => {
    const whole = composeContent(
      nextContent,
      splitBody(latestContentRef.current).body,
    );
    if (whole === latestContentRef.current && !fieldOpen) {
      // Handed over before, on a page that did not close after all.
      autosaveRef.current?.flushNow();
      return;
    }
    handleInlineChange(whole, !fieldOpen);
  };
  const handleEditorFocusChange = useCallback((focused: boolean) => {
    editorFocusedRef.current = focused;
    setEditorFocused(focused);
  }, []);

  // What autocomplete and the attachment inserts write follows the Vault's
  // link style (ADR-33). The style is read from the Vault and can change in
  // another editor, so opening the editor and every upload re-read the Vault
  // list. An upload uses the style as it stands once `refreshing` has landed.
  const embedForUpload = async (
    upload: NoteAttachmentUpload,
    noteRelativePath: string,
    refreshing: Promise<void>,
  ): Promise<string> => {
    await refreshing.catch(() => undefined);
    return attachmentEmbedText(
      linkStyleOf(latestVaultRef.current),
      upload,
      noteRelativePath,
      (targets) => resolveAssetTargets(vaultId, noteRelativePath, targets),
    );
  };

  const reviewConflict = () => {
    // The conflict review lives in source mode, which already knows how to
    // show the disk version beside the draft.
    setDraftContent(note?.content ?? "");
    setEditBaseHash(editBaseHash || (note?.content_hash ?? ""));
    setConflict(true);
    setIsEditing(true);
    const reviewedKey = noteKey;
    void (async () => {
      try {
        const res = await apiFetch(notePath);
        if (res.ok) {
          const json = (await res.json()) as VaultQualifiedNote;
          // Left meanwhile: the next note's path is another, and Source closed
          // compares nothing.
          if (
            reviewedKey !== currentNoteKeyRef.current ||
            !editingRef.current
          ) {
            return;
          }
          const disk = ownNoteOrMoved(json.note);
          if (disk && !tookSameText(disk)) {
            showConflictFor(reviewedKey, disk);
          }
        }
      } catch {
        // The banner already said what happened; source mode still holds the draft.
      }
    })();
  };

  // One arrival from a search: a visit to a note, and what was looked for.
  const searchArrival = JSON.stringify([noteKey, searchQuery, matchHeading]);
  const landedArrivalRef = useRef<string | null>(null);
  // The editor's own landing, apart: whether the note can be written is known
  // after the note is, so it can show in the other view for a moment, and the
  // view it settles in still has to land.
  const editorLandedArrivalRef = useRef<string | null>(null);
  // Answered once per arrival, since landing in one view marks the entry
  // before the other view may ask.
  const returnRef = useRef({ arrival: "", isReturn: false });
  const isReturn = useCallback(() => {
    if (returnRef.current.arrival !== searchArrival) {
      returnRef.current = {
        arrival: searchArrival,
        isReturn: landedEntriesRef?.current.has(location.key) === true,
      };
    }
    return returnRef.current.isReturn;
  }, [landedEntriesRef, location.key, searchArrival]);
  const jumpToMatchHeading = useCallback(() => {
    if (matchHeading) {
      const parts = matchHeading.split(" > ");
      const lastSegment = parts[parts.length - 1] ?? matchHeading;
      jumpToHeadingWithTail(slugifyHeading(lastSegment));
    }
  }, [matchHeading, jumpToHeadingWithTail]);

  // Jumping to the first hit is a landing gesture: it runs once per arrival,
  // never again on a later recount, which would throw the reader back to the
  // top of the note the moment they clicked something near the bottom.
  useLayoutEffect(() => {
    const hits = visibleSearchHits(readingBody);
    setReadingHits((shown) => (sameElements(shown, hits) ? shown : hits));

    // Until the note is read and its links are resolved, the body on screen
    // can still be the note being left.
    if (
      !readingBody ||
      settling ||
      noteLoadedForRef.current !== noteKey ||
      landedArrivalRef.current === searchArrival
    ) {
      return;
    }
    landedArrivalRef.current = searchArrival;
    if (isReturn()) {
      return;
    }
    landedEntriesRef?.current.add(location.key);
    if (hits.length > 0) {
      scrollElementIntoView(hits[0], { block: "center", inline: "nearest" });
    } else {
      jumpToMatchHeading();
    }
  }, [
    readingBody,
    markdown,
    settling,
    searchArrival,
    noteKey,
    isReturn,
    jumpToMatchHeading,
    landedEntriesRef,
    location.key,
  ]);

  // Parts of the body draw themselves again without the page: a note embed
  // does once its note is read, with new marks in place of the counted ones.
  useEffect(() => {
    if (!readingBody || !searchQuery) {
      return;
    }
    const observer = new MutationObserver(() => {
      const hits = visibleSearchHits(readingBody);
      setReadingHits((shown) => (sameElements(shown, hits) ? shown : hits));
    });
    observer.observe(readingBody, { childList: true, subtree: true });
    return () => observer.disconnect();
  }, [readingBody, searchQuery]);

  // The marks follow the text in both views, so the reader stays on their
  // match while an edit is saved, and starts over only on arrival (#855).
  useLayoutEffect(() => {
    setActiveSearchHit(0);
  }, [searchArrival]);
  const searchHitCount = liveEditingEnabled
    ? editorSearchHits
    : readingHits.length;
  const currentHit = Math.max(0, Math.min(activeSearchHit, searchHitCount - 1));
  useLayoutEffect(() => {
    setActiveSearchHitClass(readingHits, currentHit);
  }, [readingHits, currentHit]);

  // Where the reader was when the view changed, as a line of the note body.
  // Editing and Reading are two renderings of different heights, and the
  // switch used to land at the top of the note from anywhere in it (#844).
  // `atMatch`: on the search's match, which is then the place.
  const viewSwitchPlaceRef = useRef<{
    noteKey: string;
    line: number | null;
    atMatch: boolean;
  } | null>(null);
  const rememberSwitchPlace = useCallback(
    (from: "editing" | "reading", atMatch: boolean) => {
      const pane = document.querySelector(".note-pane");
      const paneTop = pane?.getBoundingClientRect().top ?? 0;
      viewSwitchPlaceRef.current = null;
      // At the top there is no place to keep, but for a match stepped to,
      // which the other view can draw further down.
      if ((pane?.scrollTop ?? 0) <= 40 && !(atMatch && currentHit > 0)) {
        return;
      }
      let line: number | null = null;
      if (from === "editing") {
        line = liveEditorRef.current?.topLine() ?? null;
      } else {
        // The last heading near the top stands for the place in Reading.
        for (const [id, headingLine] of headingLinesRef.current) {
          const top = document.getElementById(id)?.getBoundingClientRect().top;
          if (top !== undefined && top <= paneTop + 120) {
            line = Math.max(line ?? 0, headingLine);
          }
        }
      }
      if (line !== null || atMatch) {
        viewSwitchPlaceRef.current = {
          noteKey,
          line,
          atMatch,
        };
      }
    },
    [noteKey, currentHit],
  );
  const chooseReadingView = useCallback(
    (reading: boolean) => {
      rememberSwitchPlace(reading ? "editing" : "reading", false);
      safeSetItem(READING_VIEW_KEY, reading ? "1" : "0");
      setReadingView(reading);
    },
    [rememberSwitchPlace],
  );
  // The view that takes over goes to the place the other one was left at.
  const shownMatchRef = useRef({ hits: readingHits, current: currentHit });
  useLayoutEffect(() => {
    shownMatchRef.current = { hits: readingHits, current: currentHit };
  }, [readingHits, currentHit]);
  useEffect(() => {
    const place = viewSwitchPlaceRef.current;
    if (place === null) {
      return;
    }
    const goToMatch = (): boolean => {
      const { hits, current } = shownMatchRef.current;
      if (liveEditingEnabled) {
        return liveEditorRef.current?.scrollToHit(current) ?? false;
      }
      const hit = hits[current];
      if (!hit?.isConnected) {
        return false;
      }
      scrollElementIntoView(hit, { block: "center", inline: "nearest" });
      return true;
    };
    const goToLine = (line: number): boolean => {
      if (liveEditingEnabled) {
        markJump(line);
        liveEditorRef.current?.scrollToLine(line);
        return liveEditorRef.current !== null;
      }
      // The nearest heading at or above the line, once Reading has drawn it.
      let target: string | null = null;
      let targetLine = 0;
      for (const [headingId, headingLine] of headingLinesRef.current) {
        if (headingLine <= line && headingLine >= targetLine) {
          target = headingId;
          targetLine = headingLine;
        }
      }
      const heading = target ? document.getElementById(target) : null;
      if (heading?.closest(".note-body")) {
        markJump(targetLine);
        heading.scrollIntoView({ block: "start" });
        return true;
      }
      return !target;
    };
    let tries = 0;
    const id = window.setInterval(() => {
      tries += 1;
      const late = tries >= 20;
      const done =
        // The reader has gone on to another note.
        place.noteKey !== currentNoteKeyRef.current ||
        (place.atMatch && goToMatch()) ||
        // A match the other view does not have leaves the line to go by.
        (place.line !== null &&
          (!place.atMatch || late) &&
          goToLine(place.line));
      if (done || late) {
        viewSwitchPlaceRef.current = null;
        window.clearInterval(id);
      }
    }, 50);
    return () => window.clearInterval(id);
  }, [liveEditingEnabled, markJump]);

  // A wikilink carrying a heading arrives as a fragment. The browser used to
  // resolve it on its own, back when following one meant loading the page
  // again; routing the link keeps the app mounted, so the jump is ours to
  // make.
  //
  // `settling` is what says the body on screen is still the note that was
  // linked *from*: the note loads before its wikilinks resolve, and a heading
  // of the same name in both notes would otherwise scroll the wrong one.
  //
  // Deliberately unconditional, rather than listing the states that might have
  // put the heading on screen. The body appears once the note's fetch, its
  // wikilink resolution and its render have all landed, in an order that has
  // already changed once between a cold visit and a warm one; naming a subset
  // of them means the jump silently stops happening when the order shifts
  // again. The ref makes this a no-op after the jump, so the cost is one
  // lookup per commit while a fragment is still waiting for its heading.
  //
  // The key is the history entry, not the note, so following the same link a
  // second time jumps again the way the browser always re-jumped, while a
  // content change under a reader who has since scrolled away leaves them
  // where they are.
  const hashTarget = location.hash
    ? decodeURIComponent(location.hash.slice(1))
    : "";
  const hashJumpKey = `${location.key}:${note?.slug ?? ""}#${hashTarget}`;
  const lastHashJumpRef = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (!hashTarget || settling || lastHashJumpRef.current === hashJumpKey) {
      return;
    }
    // In the editor a heading is a line, known from the note's own text;
    // in the reading view it is an element that has to be on screen.
    const onScreen = liveEditorRef.current
      ? headingLinesRef.current.has(hashTarget)
      : !!readingBody?.querySelector(`#${CSS.escape(hashTarget)}`);
    if (!onScreen) {
      return;
    }
    lastHashJumpRef.current = hashJumpKey;
    jumpToHeadingWithTail(hashTarget);
  });

  // The same landing in the editor (#972). On every commit, and in a passive
  // effect, because the editor counts its matches in one of its own, which
  // runs before this one; a count of none causes no render to wait for.
  useEffect(() => {
    if (
      !liveEditorRef.current ||
      noteLoadedForRef.current !== noteKey ||
      editorLandedArrivalRef.current === searchArrival
    ) {
      return;
    }
    editorLandedArrivalRef.current = searchArrival;
    if (
      isReturn() ||
      !(searchQuery || matchHeading) ||
      // Another jump has its own place: the address names a heading, or the
      // reader comes out of Source at the line they were editing.
      headingLinesRef.current.has(hashTarget) ||
      returnToLineRef.current !== null
    ) {
      return;
    }
    landedEntriesRef?.current.add(location.key);
    // After React's development-only second mount, which builds the editor
    // anew and would lose the scroll.
    window.requestAnimationFrame(() => {
      if (
        currentNoteKeyRef.current === noteKey &&
        editorLandedArrivalRef.current === searchArrival &&
        !liveEditorRef.current?.scrollToHit(0)
      ) {
        jumpToMatchHeading();
      }
    });
  });

  // From the reader's first move after a landing their place is their own, and
  // the other view has nothing left to do for this arrival. That holds for the
  // buttons that change the view, and for write access that comes back minutes
  // later. Capture: the editor keeps some of its presses to itself.
  useEffect(() => {
    const settle = () => {
      if (
        landedArrivalRef.current === searchArrival ||
        editorLandedArrivalRef.current === searchArrival
      ) {
        landedArrivalRef.current = searchArrival;
        editorLandedArrivalRef.current = searchArrival;
      }
    };
    const moves = ["wheel", "touchstart", "pointerdown", "keydown", "click"];
    for (const move of moves) {
      window.addEventListener(move, settle, { capture: true, passive: true });
    }
    return () => {
      for (const move of moves) {
        window.removeEventListener(move, settle, { capture: true });
      }
    };
  }, [searchArrival]);

  // The same result picked again is a new history entry with nothing left to
  // land, and coming back to it is a return like any other.
  useEffect(() => {
    if (
      landedArrivalRef.current === searchArrival ||
      editorLandedArrivalRef.current === searchArrival
    ) {
      landedEntriesRef?.current.add(location.key);
    }
  }, [landedEntriesRef, location.key, searchArrival]);

  // Leaving the entry forgets its jump. The page outlives the visit, so
  // coming Back to a section's address found its jump already spent and
  // opened the note at the top (#844).
  useEffect(() => {
    const key = hashJumpKey;
    return () => {
      if (lastHashJumpRef.current === key) {
        lastHashJumpRef.current = null;
      }
    };
  }, [hashJumpKey]);

  const failedVault = vaultBehindFailure(activeVault, failure?.vault);

  // A folder that vanished within the last minute is one the server still
  // lists as there, so its refusal is only the system's own error. The server
  // is asked to look, once for each note opened or tried again, and the page
  // waits under the skeleton for the answer (#867). Only for this note's own
  // failure: on the first render of the next note, the last one's still stands.
  const folderInDoubt =
    !loading &&
    failure?.noteKey === noteKey &&
    !note &&
    !demoMode &&
    folderCheckedFor !== noteKey &&
    folderMayHaveGone(failure.error, failedVault);
  useEffect(() => {
    const vault = latestVaultRef.current;
    if (!folderInDoubt || !vault) {
      return;
    }
    void recheckVault(vault).then(() => {
      if (noteKey === currentNoteKeyRef.current) setFolderCheckedFor(noteKey);
    });
  }, [folderInDoubt, noteKey]);

  // Under the skeleton: with the failure cleared and nothing read yet, the
  // page would say that the note no longer exists. The server looks at a
  // missing folder first: it would otherwise answer from its last look, up to
  // a minute ago (#867).
  const tryAgain = async () => {
    setLoading(true);
    setFolderCheckedFor(null);
    if (error && failedOnMissingFolder(error, failedVault)) {
      await recheckVault(failedVault);
      if (noteKey !== currentNoteKeyRef.current) return;
    }
    await loadNote(true);
    if (noteKey === currentNoteKeyRef.current) {
      setLoading(false);
    }
  };

  if (loading || folderInDoubt) {
    return <NoteSkeleton />;
  }
  if (error && !note && isVaultNotFoundError(error)) {
    return (
      <StateBlock
        tone="error"
        title="Note Unavailable"
        description="Its Vault is no longer shared with you, or it was disconnected."
        actionLabel="Go to notes"
        onAction={() => navigate("/")}
      />
    );
  }
  if (error && !note) {
    // A note that is gone gets the way out, not a Retry that cannot bring it
    // back (#844). A failure the server calls final gets the way out too, and
    // any other may pass, so it keeps Try again beside it (#845).
    return error.status === 404 ? (
      <StateBlock
        tone="error"
        title="Note Unavailable"
        description={error.message}
        details={
          <p>
            It may have been renamed, moved or deleted. Search finds it under
            its new name.
          </p>
        }
        actionLabel="Go to notes"
        onAction={() => navigate("/")}
      />
    ) : (
      <StateBlock
        tone="error"
        title="Note Unavailable"
        description={readFailureSentence(error, failedVault, demoMode)}
        {...(error.retryable
          ? {
              actionLabel: "Try again",
              onAction: () => void tryAgain(),
              secondaryActionLabel: "Go to notes",
              onSecondaryAction: () => navigate("/"),
            }
          : {
              actionLabel: "Go to notes",
              onAction: () => navigate("/"),
            })}
      />
    );
  }
  if (!note) {
    return (
      <StateBlock title="Not Found" description="This note no longer exists." />
    );
  }

  const sourceDirty = isEditing && !isSameText(draftContent, note.content);
  // What leaving keeps, by the rule the draft is written by, so the notices
  // promise a copy exactly when there is one.
  const textKept =
    !draftStorageBlocked &&
    !copyGone &&
    (inlineDirty || (isEditing && !vaultHolds(draftContent)));
  // Leaving would lose Source's text, or may: nobody knows whether the vault
  // has it.
  const leavingLosesText =
    draftStorageBlocked || (copyGone && !vaultHolds(draftContent));
  // The top bar's place for the save state: beside the note's name on a wide
  // screen, in the strip under the bar on a phone.
  const saveStateSlot =
    saveStateAway && writeEnabled && !isEditing
      ? document.getElementById(
          isMobile ? "topbar-save-slot-phone" : "topbar-save-slot",
        )
      : null;

  const handleCancelEditing = () => {
    // The app's own question, with a way to save: the browser's box could
    // only discard or stay (#844). Of a note that is gone, it covers every
    // text the notice promised to keep. Text typed in place stays there.
    if (
      sourceDirty ||
      (addressEmpty && !inlineDirty && !vaultHolds(draftContent))
    ) {
      setAskLeaveSource(true);
      return;
    }
    discardEditing();
  };

  /** Drops what Source holds for this note, so it cannot come back later as
   * a restored draft and be saved on its own. Text typed in place that no
   * save has taken is not Source's to drop: it shows again behind it, and the
   * draft is its only copy (#974). Nor is another tab's draft (#1000), which
   * writing that copy moves to Settings when it is in the way. */
  const dropSourceDraft = () => {
    cancelDraftWrite();
    dropOwnDraft(vaultId, note.relative_path, writer);
    if (inlineDirty) {
      writeDraftNow(note.content);
    }
  };

  const discardEditing = () => {
    dropSourceDraft();
    setDraftContent(note.content);
    setEditorError(null);
    setDraftNotice(null);
    setRecoveredDraftNotice(null);
    setDraftStale(false);
    setConflict(false);
    setConflictDisk(null);
    setSaving(false);
    setIsEditing(false);

    // If the note changed on disk while we held the editor open, pick up the
    // latest now that the editor is closed. Not over unsaved text in the page:
    // that is sent again, and the server says how it stands with the disk.
    if (
      !inlineDirty &&
      (noteChangedOnDisk || revisionMovedWhileEditingRef.current)
    ) {
      revisionMovedWhileEditingRef.current = false;
      setNoteChangedOnDisk(false);
      setLoading(true);
      void loadNoteLinks();
      void (async () => {
        await loadNote(true);
        setLoading(false);
      })();
    }
  };

  /** Keeps `content` as this visit's draft, now based on `disk`. */
  const saveDraftOver = (disk: Note, content: string) => {
    const draft: NoteDraft = {
      vaultId,
      relativePath: disk.relative_path,
      content,
      baseContentHash: disk.content_hash,
      savedAt: Date.now(),
      writer,
    };
    const own = lastWrittenDraftRef.current;
    if (saveNoteDraft(vaultId, disk.relative_path, draft, { own })) {
      setCopyGone(false);
      lastWrittenDraftRef.current = draft;
    }
  };

  const handleReloadLatest = async () => {
    setSaving(true);
    setEditorError(null);
    const reloadKey = noteKey;
    try {
      const json = await readJson<VaultQualifiedNote>(
        notePath,
        "Failed loading note",
      );
      // Left for another note mid-read: this version, and the draft rebased
      // onto it, belong to a note that is no longer open (#331).
      if (reloadKey !== currentNoteKeyRef.current) {
        return;
      }
      if (!ownNoteOrMoved(json.note)) {
        return;
      }
      // Text nobody changed is only the older version, not an edit to put over
      // the latest (#1000). Read now: an upload can have added its embed.
      const newest = sourceContentRef.current;
      const untouched =
        vaultHolds(newest) || isSameText(newest, json.note.content);
      adoptDiskVersion(json.note);
      if (untouched) {
        setDraftContent(json.note.content);
      } else {
        saveDraftOver(json.note, newest);
      }
      setConflict(false);
      setConflictDisk(null);
      setNoteChangedOnDisk(false);
      setDraftStale(false);
      setDraftNotice(
        untouched
          ? "Loaded the latest version."
          : "Loaded the latest version. Your text is preserved — review it, then Save to apply your changes over the latest.",
      );
    } catch (reloadError) {
      const why = savingEndedBy(reloadError);
      if (why) {
        if (reloadKey === currentNoteKeyRef.current) {
          flagSavingEnded(why);
          setEditorError(why === "note" ? NO_NOTE_TO_LOAD : NOTHING_TO_LOAD);
        }
        return;
      }
      setEditorError(
        "Could not reload the latest version. Check your connection and try again.",
      );
    } finally {
      setSaving(false);
    }
  };

  const handleSave = async (): Promise<boolean> => {
    setSaving(true);
    setEditorError(null);
    // Everything after the round trip describes this note. If the user has
    // opened another one meanwhile, none of it may land on that one (#331).
    const savedKey = noteKey;
    // What the vault holds still, should it refuse the save.
    let stillHeld: HeldText | null = null;

    try {
      // Sent beside the page's own save still out, one of the two would be
      // refused as a conflict with the other (#990).
      const sending = autosave.hashAfterSaves(editBaseHash).then((baseHash) => {
        // After the wait, which can end in a save that says what is on disk.
        if (savedKey === currentNoteKeyRef.current) {
          stillHeld = savedContentRef.current;
          forgetSavedContent(draftContent);
        }
        return saveNoteText(vaultId, slug, draftContent, baseHash, {
          expectedRelativePath: note.relative_path,
        });
      });
      sourceSaveRef.current = sending;
      const outcome = await sending;
      clearNoteDraft(vaultId, note.relative_path, draftContent, writer);
      if (savedKey !== currentNoteKeyRef.current) {
        return true;
      }
      savedContentRef.current = {
        content: draftContent,
        hash: outcome.content_hash,
      };
      cancelDraftWrite();
      // Written before the last keystrokes, it was not the text just saved.
      dropOwnDraft(vaultId, note.relative_path, writer);
      autosave.discard();
      autosave.resume(outcome.content_hash ?? note.content_hash, true);
      setConflict(false);
      setConflictDisk(null);
      setNoteChangedOnDisk(false);
      setDraftStale(false);
      setDraftNotice(null);
      setRecoveredDraftNotice(null);
      returnToLineRef.current = sourceCaretBodyLine(draftContent);
      setIsEditing(false);
      // Not left to the end of the save, which waits for the note to be read
      // again.
      setAskLeaveSource(false);
      setInlineDirty(false);
      onWriteNotice?.(describeWriteOutcome(outcome));
      // Patch the saved content in place so the reader updates instantly without
      // a skeleton flash, then reconcile title/links in the background.
      setNote((prev) =>
        prev
          ? {
              ...prev,
              content: draftContent,
              content_hash: outcome.content_hash ?? prev.content_hash,
            }
          : prev,
      );
      await loadNote(false);
      await loadNoteLinks();
      return true;
    } catch (saveError) {
      // Text changed back after a refusal is no edit. Without an answer it can
      // be one, since the save may have landed; and so is unchanged text that
      // was asked to go over someone else's.
      const wantedOverTheirs =
        isConflictError(saveError) && vaultHeld(stillHeld, draftContent);
      if (
        savedKey === currentNoteKeyRef.current &&
        isRefusedWrite(saveError) &&
        !wantedOverTheirs
      ) {
        savedContentRef.current ??= stillHeld;
        // Unchanged text can have got one while the answer was out.
        if (vaultHolds(draftContent)) {
          cancelDraftWrite();
          dropOwnDraft(vaultId, note.relative_path, writer);
        }
      }
      const saveEndedBy = savingEndedBy(saveError);
      if (onDemoRefusal?.(saveError)) {
        if (savedKey !== currentNoteKeyRef.current) {
          return false;
        }
        setIsEditing(false);
        setInlineDirty(false);
      } else if (savedKey !== currentNoteKeyRef.current) {
        // The draft for the note that failed is still in its store, which no
        // page looks in once that note is gone.
        if (savingEndedBy(saveError)) {
          void holdDraftIfGone(vaultId, note.relative_path, slug);
        }
        return false;
      } else if (isNoteMovedError(saveError)) {
        // Nothing was written. The draft stays filed under this note's path
        // and comes back when the note is opened at its new address (#627).
        setNoteMoved(true);
        setEditorError(OTHER_NOTE_HERE);
      } else if (saveEndedBy) {
        void handleSavingEnded(saveEndedBy);
        setEditorError(saveEndedBy === "note" ? NO_NOTE_HERE : NOTHING_SAVED);
      } else if (isConflictError(saveError)) {
        setConflict(true);
        // Set before the read below, which the user can outlast by leaving.
        setEditorError(
          "This note changed on disk since you started editing. Review the disk version against your draft before saving again.",
        );
        try {
          const res = await apiFetch(notePath);
          if (res.ok) {
            const json = (await res.json()) as VaultQualifiedNote;
            if (savedKey !== currentNoteKeyRef.current) return false;
            const disk = ownNoteOrMoved(json.note);
            if (disk && !tookSameText(disk)) {
              showConflictFor(savedKey, disk);
            }
          }
        } catch {
          // The generic conflict error still leaves the draft safe in the editor.
        }
      } else if (
        saveError instanceof TypeError ||
        (saveError instanceof DOMException && saveError.name === "AbortError")
      ) {
        // No answer at all: the browser's "Failed to fetch" said neither
        // what happened nor that the text was safe (#844).
        setEditorError(
          "Could not reach the Hatchdoor server, so this was not saved. Your text is still here: press Save again when the connection is back.",
        );
      } else if (saveError instanceof Error) {
        setEditorError(saveError.message);
      } else {
        setEditorError("Failed saving note.");
      }
      return false;
    } finally {
      setSaving(false);
      setLoading(false);
      // Whichever question asked for the save, none stays over its reason.
      if (savedKey === currentNoteKeyRef.current) setAskLeaveSource(false);
    }
  };

  /** The save of Source's own buttons, which a move made meanwhile waits for. */
  const saveFromPage = () => trackSave(handleSave());

  const handleUseConflictDiskVersion = () => {
    if (!conflictNote) {
      return;
    }
    adoptDiskVersion(conflictNote);
    setDraftContent(conflictNote.content);
    saveDraftOver(conflictNote, conflictNote.content);
    setConflict(false);
    setConflictDisk(null);
    setNoteChangedOnDisk(false);
    setDraftStale(false);
    setEditorError(null);
    setDraftNotice("Using the disk version. Edit it, then Save when ready.");
  };

  const handleKeepConflictDraft = () => {
    if (!conflictNote) {
      return;
    }
    adoptDiskVersion(conflictNote);
    saveDraftOver(conflictNote, draftContent);
    setConflict(false);
    setConflictDisk(null);
    setNoteChangedOnDisk(false);
    setDraftStale(false);
    setEditorError(null);
    setDraftNotice(
      "Keeping your draft against the latest disk version. Review it, then Save again.",
    );
  };

  const handleUploadAttachment = async (
    file: File,
  ): Promise<UploadedAttachment> => {
    const refreshing = refreshVaultCollection();
    const result = await uploadNoteAttachment(
      file,
      note.relative_path,
      (uploadFile, targetRelativePath) =>
        uploadAttachment(vaultId, uploadFile, targetRelativePath),
    );
    return {
      path: result.embedPath,
      embed: await embedForUpload(result, note.relative_path, refreshing),
    };
  };

  // Links never cross Vaults, and a Markdown link needs a path in this one.
  const vaultNoteCandidates = noteCandidates.filter(
    (candidate) => candidate.vault_id === vaultId,
  );
  // Where this note answers now, once its slug went to another note (#627).
  const movedTo =
    (noteMoved || addressEmpty) && movedLookup.kind === "taken"
      ? `/v/${encodeURIComponent(vaultId)}/n/${encodeURIComponent(movedLookup.slug)}`
      : null;

  // A wikilink in the editor resolves the way the reading view's does (#544):
  // the server answers by title, alias or path, and the label is the target
  // without its folders, as the rendered link shows it. An archived note
  // keeps the path, the way the reading view keeps it.
  const resolveNoteTarget = async (target: string) => {
    const hit = await resolveNoteLink(target);
    return {
      label: hit ? wikilinkLabel(target, hit.archived === true) : target,
      missing: !hit,
    };
  };
  const createFromLink =
    writeEnabled && activeVault?.capabilities.mutate !== false
      ? onCreateNoteFromLink
      : undefined;
  // Opens the note at the heading or the block the link names, by the
  // anchor the reading view's link carries. The editor has no block to scroll
  // to, so a block link opened into it lands at the top. A link that names no
  // note offers to create it, where the Vault can take one (#851).
  const openLinkedNote = async (link: NoteLinkRef, notePath: string) => {
    const hit = await findLinkedNote(vaultId, notePath, link);
    // The person may have gone to another note or left for another page.
    if (noteKey !== currentNoteKeyRef.current || !onScreenRef.current) {
      return;
    }
    if (hit === undefined) {
      onWriteNotice?.(LINK_CHECK_FAILED);
      return;
    }
    if (hit === null) {
      createFromLink?.(vaultId, link, notePath);
      return;
    }
    const anchor = noteLinkAnchor(link);
    navigate(
      `/v/${encodeURIComponent(vaultId)}/n/${hit.slug}${anchor ? `#${anchor}` : ""}`,
    );
  };
  const openMissingLink = createFromLink
    ? (link: NoteLinkRef, notePath: string) =>
        void openLinkedNote(link, notePath)
    : null;

  const formatNoteLink = (candidate: ExplorerNote): string => {
    const target = vaultNoteCandidates.find(
      (vaultNote) => vaultNote.slug === candidate.slug,
    );
    if (!target) {
      return `[[${candidate.title}]]`;
    }
    return noteLinkText(
      linkStyleOf(activeVault),
      candidate.title,
      target.relativePath,
      note.relative_path,
      vaultNoteCandidates.map((vaultNote) => vaultNote.relativePath),
    );
  };

  return (
    <div className="note-page-layout" data-note-width={noteWidth}>
      <LeaveGuard
        // No save can answer for a note that is gone, and its text is kept on
        // the way out like text typed in place, where the browser can keep it.
        when={
          sourceDirty &&
          (emptyLookup !== "gone" || leavingLosesText || runningSave !== null)
        }
        // The draft follows the note to its new address.
        keepsWork={(next) => next.pathname === movedTo && !leavingLosesText}
        message={SOURCE_UNSAVED_MESSAGE}
        runningSave={runningSave}
        onSave={handleSave}
        onDiscard={() => {
          dropSourceDraft();
          // Cancel's question can be open behind this one, and is answered too.
          setAskLeaveSource(false);
        }}
      />
      {askLeaveSource ? (
        <LeaveDialog
          message={SOURCE_UNSAVED_MESSAGE}
          saving={saving}
          onStay={() => setAskLeaveSource(false)}
          onLeave={() => {
            setAskLeaveSource(false);
            discardEditing();
          }}
          onSave={() => {
            // Open until the save is answered, as when a link asks. Cancel
            // takes no focus while the save runs, so closing first lost the
            // keyboard's place when the save failed (#881).
            void saveFromPage();
          }}
        />
      ) : null}
      {saveStateSlot
        ? createPortal(
            <SaveState
              status={autosave.status}
              savedAt={autosave.savedAt}
              unsaved={inlineDirty}
            />,
            saveStateSlot,
          )
        : null}
      <article className="note-content" data-tail={tailArmed}>
        {/* On a phone the top bar's breadcrumb is hidden, and nothing else
            said which Vault and folder the note is in (#844, chosen
            2026-12-23). */}
        {isMobile ? (
          <p className="note-page-place">
            {vaultName ? <span>{vaultName}</span> : null}
            {vaultName && noteFolderOf(note.relative_path) ? (
              <span className="note-page-place-sep" aria-hidden="true">
                /
              </span>
            ) : null}
            {noteFolderOf(note.relative_path) ? (
              <span className="note-page-place-here">
                {noteFolderOf(note.relative_path)}
              </span>
            ) : null}
          </p>
        ) : null}
        <div className="note-page-heading">
          <h2 className="note-page-title">{note.title}</h2>
        </div>
        {error ? <StatusBadge tone="warn" text="Showing cached note" /> : null}
        {noteMoved && movedLookup.kind === "gone" ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              This address now opens a different file than {note.relative_path}.
              Hatchdoor cannot tell whether this note was moved or another file
              took its address, so it stopped saving here.
              {!textKept
                ? null
                : " Opening what is here now keeps your unsaved edit in Settings, under Unsaved drafts."}
            </div>
            <UiButton className="close-note" onClick={openAddressAfresh}>
              Open what is here now
            </UiButton>
          </div>
        ) : null}
        {(noteMoved &&
          (movedLookup.kind === "taken" || movedLookup.kind === "unknown")) ||
        emptyLookup === "taken" ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              {emptyLookup === "taken"
                ? "This note has a new address"
                : "This address now opens a different note"}
              , so Hatchdoor stopped saving here.
              {!textKept
                ? null
                : ` Your edits are kept for ${note.relative_path}.`}
            </div>
            {movedTo ? (
              <UiButton
                className="close-note"
                onClick={() => navigate(movedTo)}
              >
                Open it
              </UiButton>
            ) : (
              <UiButton
                className="close-note"
                onClick={() => setLookupAttempt((current) => current + 1)}
              >
                Try again
              </UiButton>
            )}
          </div>
        ) : null}
        {emptyLookup === "gone" &&
        !isEditing &&
        (autosave.status === "conflict" || autosave.status === "error") ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              {`Edits aren't saving. ${goneSentence}${textKept ? KEPT_FOR_SETTINGS : ""}`}
            </div>
          </div>
        ) : null}
        {!noteMoved &&
        !resendIsPointless &&
        (autosave.status === "conflict" ||
          (autosave.status === "error" && !autosaveDemoRefusal)) ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              {autosave.status === "conflict"
                ? "Edits aren't saving. This note changed somewhere else."
                : `Edits aren't saving. Hatchdoor could not reach the vault.${textKept ? KEPT_HERE : ""}`}
            </div>
            {/* A save that simply failed is sent again; Review, the way into
                the comparison, was the only button, and it opened a conflict
                screen for a dropped connection (#844). */}
            {autosave.status === "error" ? (
              <UiButton className="close-note" onClick={retryAutosave}>
                Try again
              </UiButton>
            ) : null}
            <UiButton className="close-note" onClick={reviewConflict}>
              Review
            </UiButton>
          </div>
        ) : null}
        {draftStorageBlocked ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              Your browser isn&rsquo;t storing drafts, so saving is the only way
              to keep this edit.
            </div>
          </div>
        ) : null}
        {noteChangedOnDisk && !isEditing ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              This note changed on disk while your edit was waiting to save.
              Open Source to compare the two before writing over it.
            </div>
          </div>
        ) : null}
        {recoveredDraftNotice && !isEditing ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">{recoveredDraftNotice}</div>
            <button
              type="button"
              className="write-notice-dismiss"
              aria-label="Dismiss notice"
              onClick={() => setRecoveredDraftNotice(null)}
            >
              ×
            </button>
          </div>
        ) : null}
        {writeEnabled ? (
          <SyncConflictNotice
            vault={activeVault}
            relativePath={note.relative_path}
          />
        ) : null}
        <BeforeWriteAccessChange
          writeEnabled={writeEnabled}
          noteKey={noteKey}
          onChange={() => {
            if (
              !isEditing &&
              !readingView &&
              noteLoadedForRef.current === noteKey
            ) {
              rememberSwitchPlace(
                writeEnabled ? "editing" : "reading",
                // A return has the reader's own place, until they step.
                searchHitCount > 0 && (currentHit > 0 || !isReturn()),
              );
            }
          }}
        />
        {searchHitCount > 0 ? (
          <SearchHitNavigator
            totalHits={searchHitCount}
            activeHit={currentHit}
            onClose={() =>
              navigate(
                { pathname: location.pathname, hash: location.hash },
                { replace: true },
              )
            }
            onSelect={(nextIndex) => {
              setActiveSearchHit(nextIndex);
              if (liveEditingEnabled) {
                liveEditorRef.current?.scrollToHit(nextIndex);
                return;
              }
              const target = readingHits[nextIndex];
              scrollElementIntoView(target, {
                block: "center",
                inline: "nearest",
              });
            }}
          />
        ) : null}
        {/* Reading chrome only: the editor carries its own frontmatter form,
            so the grid above it said everything twice (#530). */}
        {isEditing ? null : (
          <NoteProperties
            // A field left open hands its value over as it goes away. That
            // has to happen in the render that changes the note, as with the
            // editor below, while the page still saves for the note left.
            key={noteKey}
            // Sharing the title's line cost the title width, and a long one
            // wrapped around them.
            actions={
              writeEnabled ? (
                <div className="note-inline-actions" ref={setInlineActionsEl}>
                  <SaveState
                    status={autosave.status}
                    savedAt={autosave.savedAt}
                    unsaved={inlineDirty}
                  />
                  {/* The three views as one joined switch, the one showing
                      filled. The view a note opens in had no name: there
                      were two buttons for three states, and neither was lit
                      while you could type (#844, chosen 2026-12-23). Source
                      is never the lit one here, since it replaces this row
                      with its own. */}
                  <div
                    className="note-view-switch"
                    role="group"
                    aria-label="View"
                  >
                    <UiButton
                      className="close-note note-view-toggle"
                      aria-pressed={!readingView}
                      onClick={() => chooseReadingView(false)}
                    >
                      Editing
                    </UiButton>
                    <UiButton
                      className="close-note note-view-toggle"
                      aria-pressed={readingView}
                      onClick={() => chooseReadingView(true)}
                    >
                      Reading
                    </UiButton>
                    <UiButton
                      className="close-note note-edit-button"
                      onClick={startEditing}
                    >
                      Source
                      {/* Shown only where the key works. With the note
                          editable in place a click puts the caret in it, and
                          E then types an "e" into the note (#844). */}
                      {isMobile || liveEditingEnabled ? null : (
                        <span className="shortcut-hint" aria-hidden="true">
                          E
                        </span>
                      )}
                    </UiButton>
                  </div>
                </div>
              ) : readOnlyVault ? (
                <span
                  className="note-inline-actions"
                  title="This Vault is read-only here: you can read and search its notes, not change them."
                >
                  <StatusBadge tone="warn" text="Read-only" />
                </span>
              ) : null
            }
            properties={parsed.properties}
            vaultName={vaultName}
            content={note.content}
            editable={inlineEditingEnabled}
            onChange={handlePropertiesChange}
            onFieldOpen={handleFieldOpen}
            collapsed={propertiesCollapsed}
            onToggleCollapsed={togglePropertiesCollapsed}
            onTagSelect={(tag) => onTagSelect(tag, vaultId)}
          />
        )}
        {/* Between the desktop breakpoint and the TOC column's own (920 to
            1160px) the headings fold into this strip; below 920 the shell's
            scope row carries them as a chip (#530). */}
        <NoteTocMobile
          headings={visibleHeadings}
          current={currentHeading}
          onJump={jumpToHeadingWithTail}
        />
        {heldDraftsPresent && !heldDraftsBannerDismissed && !demoMode ? (
          <div className="write-notice" role="status">
            <div className="write-notice-messages">
              <span>
                Unsaved drafts are being held.{" "}
                <Link to="/settings">Find them in Settings</Link>.
              </span>
            </div>
            <button
              type="button"
              className="write-notice-dismiss"
              aria-label="Dismiss notice"
              onClick={() => setHeldDraftsBannerDismissed(true)}
            >
              ×
            </button>
          </div>
        ) : null}
        {isEditing ? (
          <NoteEditor
            content={draftContent}
            saving={saving}
            unsaved={sourceDirty}
            error={editorError}
            notice={
              emptyLookup === "gone"
                ? `${goneSentence}${textKept ? KEPT_FOR_SETTINGS : ""}`
                : emptyLookup === "unknown"
                  ? `Hatchdoor found no note at this address and could not find out where it went.${textKept ? KEPT_HERE : ""} Reload latest looks again.`
                  : noteChangedOnDisk
                    ? "This note changed on disk while you were editing. Reload the latest version before saving to avoid overwriting those changes."
                    : draftNotice
            }
            canReload={
              emptyLookup === "unknown" ||
              ((conflict || noteChangedOnDisk || draftStale) &&
                emptyLookup === null)
            }
            noteCandidates={
              activeVault?.link_style === "markdown"
                ? vaultNoteCandidates
                : noteCandidates
            }
            formatNoteLink={formatNoteLink}
            conflictReview={
              conflictNote
                ? {
                    diskContent: conflictNote.content,
                    draftContent,
                    onUseDisk: handleUseConflictDiskVersion,
                    onKeepDraft: handleKeepConflictDraft,
                  }
                : null
            }
            onChange={setDraftContent}
            onSave={async () => {
              await saveFromPage();
            }}
            onReload={handleReloadLatest}
            onCancel={handleCancelEditing}
            onUploadAttachment={handleUploadAttachment}
            onDemoRefusal={onDemoRefusal}
            onUploadNotice={(message) => onWriteNotice?.(message)}
            renderPreview={(value) => (
              <NotePreview
                vaultId={vaultId}
                vaultName={vaultName}
                content={value}
                relativePath={note.relative_path}
                slug={note.slug}
              />
            )}
          />
        ) : liveEditingEnabled ? (
          <div className="note-body" dir="auto">
            {/* The saved-query tables inside the editor's `base` widgets read
                the results the server evaluated for the note on disk; a
                block being edited matches none until its save lands. */}
            <SavedQueryProvider
              state={savedQueries}
              vaultId={vaultId}
              markdown={splitBody(note.content).body}
            >
              <LiveEditor
                key={noteKey}
                ref={liveEditorRef}
                value={splitBody(note.content).body}
                searchQuery={searchQuery}
                currentHit={currentHit}
                touch={isCoarsePointer()}
                noteCandidates={vaultNoteCandidates}
                formatNoteLink={formatNoteLink}
                resolveNote={resolveNoteTarget}
                onOpenNote={(link) =>
                  void openLinkedNote(link, note.relative_path)
                }
                isMissingNote={(link) =>
                  isKnownMissing(vaultId, note.relative_path, link)
                }
                resolveAssetSrc={(raw, form) =>
                  cachedAssetHref(vaultId, raw, note.relative_path, form)
                }
                assetsResolvedFor={resolvedFor}
                linksRevision={linksRevision}
                onChange={handleEditorChange}
                onCommit={handleEditorCommit}
                onFocusChange={handleEditorFocusChange}
                onSearchHits={setEditorSearchHits}
                onUploadAttachment={handleUploadAttachment}
                onUploadNotice={(message) => onWriteNotice?.(message)}
                onUploadError={(uploadError) => {
                  if (onDemoRefusal?.(uploadError)) {
                    return;
                  }
                  onWriteNotice?.(
                    uploadError instanceof Error
                      ? uploadError.message
                      : "Upload failed.",
                  );
                }}
              />
            </SavedQueryProvider>
          </div>
        ) : (
          <div ref={setReadingBody} className="note-body" dir="auto">
            <NoteEmbedContext.Provider value={embedScope}>
              <SavedQueryProvider
                state={savedQueries}
                vaultId={vaultId}
                markdown={renderedMarkdown}
              >
                <MissingLinkContext.Provider value={openMissingLink}>
                  <ResolvedAssetsContext.Provider value={assets}>
                    <ReactMarkdown
                      urlTransform={noteUrlTransform}
                      remarkPlugins={NOTE_REMARK_PLUGINS}
                      rehypePlugins={rehypePlugins}
                      components={markdownComponents}
                    >
                      {renderedMarkdown}
                    </ReactMarkdown>
                  </ResolvedAssetsContext.Provider>
                </MissingLinkContext.Provider>
              </SavedQueryProvider>
            </NoteEmbedContext.Provider>
          </div>
        )}
        {/* Links come after the text (#530): backlinks are what a reader
            consults once they have read, and every outgoing link is already
            a link in the body above. */}
        {isEditing ? null : (
          <NoteLinksPanel vaultId={vaultId} links={noteLinks} />
        )}
      </article>

      <NoteTocDesktop
        headings={visibleHeadings}
        current={currentHeading}
        onJump={jumpToHeadingWithTail}
      />
    </div>
  );
}

/** Calls `onChange` when write access to a note comes or goes, while the view
 * that is about to be replaced still stands: an effect runs after it is gone. */
class BeforeWriteAccessChange extends Component<{
  writeEnabled: boolean;
  noteKey: string;
  onChange: () => void;
}> {
  getSnapshotBeforeUpdate(before: Readonly<typeof this.props>): null {
    if (
      before.writeEnabled !== this.props.writeEnabled &&
      before.noteKey === this.props.noteKey
    ) {
      before.onChange();
    }
    return null;
  }

  // React asks for one beside the snapshot.
  componentDidUpdate(): void {}

  render(): null {
    return null;
  }
}

/** A note in the Vault's current sync conflict stays editable, but an edit
 * made before the conflict is resolved on the Git host can conflict again on
 * the same lines (ADR-30), so the page says so. */
function SyncConflictNotice({
  vault,
  relativePath,
}: {
  vault: VaultSummary | undefined;
  relativePath: string;
}) {
  if (!noteInSyncConflict(vault, relativePath)) return null;
  return (
    <p className="note-editor-notice" role="status">
      This note is part of a sync conflict with the Vault&rsquo;s remote. Edits
      made before the conflict is resolved may conflict again, so resolve it
      first from the Vault&rsquo;s settings.
    </p>
  );
}
