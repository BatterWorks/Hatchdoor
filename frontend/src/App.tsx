import {
  useCallback,
  useMemo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import {
  Navigate,
  Route,
  Routes,
  useLocation,
  useMatch,
  useNavigate,
  useNavigationType,
} from "react-router-dom";

import "./App.css";
import "./noteEnhancements.css";
import { isVisitingKnown, useVisiting } from "./lib/visiting";
import { AppTopbar } from "./app/AppTopbar";
import { loadDemoAnalytics } from "./app/demoAnalytics";
import {
  DRAWER_OPEN_KEY,
  EXPLORER_SCROLL_TOP_KEY,
  RECENT_NOTES_COLLAPSED_KEY,
  EXPANDED_FOLDERS_KEY,
  LAST_NOTE_KEY,
  NOTE_PROPERTIES_COLLAPSED_KEY,
  RECENT_NOTES_KEY,
  SCOPE_ZONE_COLLAPSED_KEY,
  SIDEBAR_WIDTH_KEY,
} from "./app/constants";
import { ExplorerPane, type StartupProgress } from "./app/ExplorerPane";
import { HomePage } from "./app/HomePage";
import { pageName, usePageTitle } from "./app/pageTitle";
import {
  clampSidebarWidth,
  getStoredNumber,
  getStoredRecentNotes,
  clearStoredLastNote,
  forgetLastNoteForVault,
  getStoredLastNote,
  getStoredLastNoteForVault,
  getStoredExpandedFolders,
  isEditableTarget,
  pruneStoredLastNotesByVault,
  rememberLastNoteForVault,
  safeGetItem,
  safeSetItem,
} from "./lib/storage";
import { useIsMobile } from "./hooks/useIsMobile";
import { useTheme } from "./hooks/useTheme";
import {
  type AuthRefusal,
  noteSignedIn,
  noteSignedInAgain,
  onHttpsNeeded,
  onUnauthorized,
} from "./api/api";
import { signInAlreadyTried, startProxySignIn } from "./api/proxySignIn";
import { heldEdit, isAppReloadHeld } from "./lib/reloadGuard";
import { copyText } from "./lib/clipboard";
import { NoteActionsDialog } from "./components/NoteActionsDialog";
import { WriteNotice } from "./components/WriteNotice";
import {
  NotePage,
  type NotePlace,
  type NotePlaceHandle,
} from "./components/NotePage";
import { SignInPrompt } from "./components/SignInPrompt";
import { isAppCovered } from "./lib/appCovered";
import { NOTHING_CHANGES, onNothingChanges } from "./lib/nothingChanges";
import { GraphPage } from "./components/graph/GraphPage";
import { SettingsPage } from "./features/settings/SettingsPage";
import {
  type KeptEdit,
  lastSignedInAs,
  readSession,
  HttpsNeededPage,
  InviteRoute,
  ResetRoute,
  SERVICE_PATHS,
  ServiceReturnRoute,
  SetupRoute,
  SinceLastVisit,
  SignedOutPage,
  SignInRoute,
  SIGN_IN_PATH,
  lastProofNews,
  noteProofNews,
  useAmAdmin,
} from "./features/signing-in";
import { useLayoutSettings } from "./features/settings";
import { StatsPage } from "./components/StatsPage";
import { StateBlock } from "./components/ui";
import { useCreateFromLink } from "./hooks/useCreateFromLink";
import { useNoteActions } from "./hooks/useNoteActions";
import { useChangedRows } from "./hooks/useChangedRows";
import { useVaultTree } from "./hooks/useVaultTree";
import { resolvePrimaryVaultId, useVaultScope } from "./hooks/useVaultScope";
import {
  refreshVaultCollection,
  useVaultCollection,
  useVaultProjection,
} from "./vaults";
import { scopeName } from "./app/vaultSlotLogic";
import { useWriteMode } from "./hooks/useWriteMode";
import {
  appPerson,
  isSomeoneElseSignedIn,
  takeAppPerson,
} from "./lib/appPerson";
import { reloadByItself } from "./lib/unattended";
import { claimDrafts, pruneNoteDrafts } from "./lib/writeDrafts";
import { isDemoReadOnlyError } from "./api/writeApi";
import type { NoteHeading } from "./lib/noteHeadings";
import type { ActiveNoteMeta, RecentNote, VaultId, VaultScope } from "./types";
import { StartupGate } from "./startup/StartupGate";
import {
  useStartupStatus,
  type StartupStatus,
} from "./startup/useStartupStatus";
import {
  CONTEXTUAL_HELP,
  ContextualHelpLink,
  type ContextualHelp,
  HelpProvider,
  useHelp,
} from "./features/help";
import { SearchDialog, useSearch } from "./features/search";
import {
  fetchFreshInstall,
  FirstRunChecklist,
  recordSearchResults,
  reopenFirstRun,
  shouldShowFirstRun,
  useFirstRunState,
} from "./features/first-run";
import { UpdateBanner } from "./features/update-banner";
import { WhatsNew } from "./features/whats-new";

function VaultWorkspace({
  startupStatus,
  modelSetupError = null,
  onRetryModelSetup,
}: {
  startupStatus: StartupStatus | null;
  /** Why the last "Retry setup" did not start (#642). */
  modelSetupError?: string | null;
  onRetryModelSetup: () => void;
}) {
  const [drawerOpen, setDrawerOpen] = useState<boolean>(() => {
    return safeGetItem(DRAWER_OPEN_KEY) === "1";
  });
  const [sidebarWidth, setSidebarWidth] = useState<number>(() =>
    getStoredNumber(SIDEBAR_WIDTH_KEY, 268, 220, 420),
  );
  const [isOnline, setIsOnline] = useState(() => navigator.onLine);
  const [activeNote, setActiveNote] = useState<ActiveNoteMeta | null>(null);
  // The open note's headings, for the phone's "On this page" chip (#530).
  const [currentHeading, setCurrentHeading] = useState<number>();
  const [noteHeadings, setNoteHeadings] = useState<NoteHeading[]>([]);
  const [recentNotes, setRecentNotes] = useState<RecentNote[]>(() =>
    getStoredRecentNotes(),
  );
  const [expandedFolders, setExpandedFolders] = useState<
    Record<string, boolean>
  >(() => getStoredExpandedFolders());
  const [actionsMenuOpen, setActionsMenuOpen] = useState(false);
  const [scopeSheetOpen, setScopeSheetOpen] = useState(false);
  const [mobileDrawerTop, setMobileDrawerTop] = useState(0);
  const [visualViewportHeight, setVisualViewportHeight] = useState(
    () => window.visualViewport?.height ?? window.innerHeight,
  );
  const [editRequestId, setEditRequestId] = useState(0);
  const location = useLocation();
  const navigate = useNavigate();
  // The one route that shows a note, and so the one state a scope switch is
  // allowed to navigate out of. Matched by the router itself rather than by a
  // second spelling of the path.
  const noteRoute = useMatch("/v/:vaultId/n/:slug");
  const onNoteRoute = noteRoute !== null;
  const addressedVaultId = noteRoute?.params.vaultId;
  usePageTitle(activeNote);
  const isMobile = useIsMobile(920);
  const { theme, setTheme } = useTheme();
  const help = useHelp();

  const [scope, setScope, scopeFallbackNotice] = useVaultScope();
  const {
    vaults,
    demoMode,
    loading: vaultsLoading,
    readState: collectionReadState,
    error: collectionError,
    recovery: registryRecovery,
    noteCounts: vaultNoteCounts,
    revision: collectionRevision,
    allVaults,
    unreadableVaults,
    listedForAdmin,
    refresh: loadVaults,
  } = useVaultCollection();
  const vaultProjection = useVaultProjection();
  const hasRegistryRecovery = Boolean(registryRecovery);
  const primaryVaultId = resolvePrimaryVaultId(activeNote?.vaultId, vaults);

  const changedRows = useChangedRows(scope);
  const {
    tree,
    vaultTrees,
    loadingTree,
    treeError,
    treePartial,
    treeMissingVaults,
    modifiedNotes,
    modifiedNotesTotal,
    modifiedNotesPartial,
    modifiedNotesMissingVaults,
    modifiedNotesError,
    moreModifiedNotesError,
    vaultRevision,
    folderPathsByVault,
    noteCandidates,
    loadTree,
    loadModifiedNotes,
    loadMoreModifiedNotes,
  } = useVaultTree(scope, changedRows.asked, changedRows.visit);
  // Every enabled Vault, whatever the browsing scope: a note can be created in
  // a Vault that is not currently being browsed, and the picker says so.
  const dialogVaults = useMemo(
    () =>
      vaults.map((vault) => ({
        vaultId: vault.vault_id,
        name: vault.name,
        writable: vault.capabilities.mutate,
      })),
    [vaults],
  );
  const refreshVault = useCallback(async () => {
    await loadTree();
    await loadModifiedNotes();
  }, [loadModifiedNotes, loadTree]);
  const {
    writeEnabled,
    writeRefused,
    writeWarnings,
    dismissWarnings,
    writeNotice,
    setWriteNotice,
    dismissWriteNotice,
    recheck: recheckWriteMode,
  } = useWriteMode(primaryVaultId, {
    demoMode,
    revision: collectionRevision,
  });
  // While a note in another Vault loads, write mode may still describe the
  // previous or first Vault. Do not show or remember that Vault's warnings
  // as if they belonged to the addressed note. A Vault shared for reading is
  // as its owner wants it, so nothing warns about it.
  const isSharedForReading =
    vaults.find((vault) => vault.vault_id === primaryVaultId)?.access?.level ===
    "read";
  const visibleWriteWarnings =
    isSharedForReading ||
    (noteRoute && noteRoute.params.vaultId !== primaryVaultId)
      ? []
      : writeWarnings;
  // A stored scope whose Vault left the browsing list has already been put
  // back to All Vaults by `useVaultScope` (#335); the shared notice strip says
  // why, so the explorer widening on its own is not a mystery.
  useEffect(() => {
    if (scopeFallbackNotice) {
      setWriteNotice(scopeFallbackNotice.message);
    }
  }, [scopeFallbackNotice, setWriteNotice]);
  // What a sign-in at the outside service came to, asked for as a proof on the
  // page that is open again now.
  useEffect(() => {
    const news = lastProofNews();
    if (news) {
      setWriteNotice(news);
    }
    return () => noteProofNews(null);
  }, [setWriteNotice]);
  // `demoMode` defaults to `false` until Vault discovery's fetch resolves
  // (#152) — the same gap the "/settings" route itself guards below.
  // Without `!vaultsLoading` here, the sidebar footer's Settings link would
  // render and stay clickable for that entire fetch on a demo instance.
  // On a demo they are there for a visitor who looks around as somebody.
  const visiting = useVisiting();
  const isVisitor = visiting === true;
  const settingsEnabled = !vaultsLoading && (!demoMode || isVisitor);
  // Whether Changed on disk and Recently viewed show, in the sidebar and on
  // Home (#684), and how wide a note's text may run (#698).
  // The server's settings answer admins only, so nobody else asks for them:
  // they get the defaults, like a demo's visitors.
  const amAdmin = useAmAdmin();
  const serverSettingsEnabled = settingsEnabled && amAdmin !== false;
  // Another admin can give or take the role while this is open. The list of
  // Vaults hears of it, and who is signed in is then asked again.
  const listedForAdminBefore = useRef(listedForAdmin);
  useEffect(() => {
    if (listedForAdminBefore.current === listedForAdmin) return;
    listedForAdminBefore.current = listedForAdmin;
    if (amAdmin !== null && amAdmin !== listedForAdmin) void readSession();
  }, [amAdmin, listedForAdmin]);
  const { sidebarSections, noteWidth } = useLayoutSettings({
    settingsEnabled: serverSettingsEnabled,
    demoMode: (demoMode && !isVisitor) || amAdmin === false,
  });
  // The first-run checklist (#419): on a fresh install (#424) until closed,
  // or once reopened from Help, and never in demo mode.
  const firstRun = useFirstRunState();
  const [freshInstall, setFreshInstall] = useState(false);
  useEffect(() => {
    if (!settingsEnabled || demoMode) return;
    const controller = new AbortController();
    void fetchFreshInstall(controller.signal).then((fresh) => {
      if (!controller.signal.aborted) setFreshInstall(fresh);
    });
    return () => controller.abort();
  }, [settingsEnabled, demoMode]);
  // It connects folders and agents, which is an admin's to do.
  const showFirstRun =
    settingsEnabled &&
    amAdmin === true &&
    shouldShowFirstRun({
      demoMode,
      freshInstall,
      dismissed: firstRun.dismissed,
      reopened: firstRun.reopened,
    });
  // A demo_read_only refusal is the one write error rendered in the app's
  // own words rather than the server's (#152). `writeEnabled` already stays
  // false once the collection knows it is on a demo instance, and re-derives
  // when the backend flips into demo mode (#339), so every write affordance
  // this flag gates (New note, Edit, attachment drop) disappears on its own.
  // This handler is the backstop for a write that reaches the server before
  // the shell has noticed: one sentence in the shared notice strip, no retry,
  // and the app re-asks the server what it is permitted to do — both the
  // collection (which carries `demo_mode`) and `write-capabilities` itself.
  const handleDemoRefusal = useCallback(
    (error: unknown): boolean => {
      if (!isDemoReadOnlyError(error)) {
        return false;
      }
      setWriteNotice(NOTHING_CHANGES);
      void loadVaults();
      recheckWriteMode();
      return true;
    },
    [loadVaults, recheckWriteMode, setWriteNotice],
  );
  // The pages of Settings ask for the same words after a change made with one
  // press (#1053).
  useEffect(
    () => onNothingChanges(() => setWriteNotice(NOTHING_CHANGES)),
    [setWriteNotice],
  );
  const {
    searchOpen,
    setSearchOpen,
    searchQuery,
    setSearchQuery,
    searchIncludeContent,
    setSearchIncludeContent,
    searchResults,
    searchCloseMatch,
    searchPartial,
    searchMissingVaultNames,
    searchParticipants,
    searchInitialVaultFilter,
    searchLoading,
    searchError,
    searchInputRef,
    openSearchForTag,
  } = useSearch();
  // A search that found something proves the notes are indexed, which ticks
  // the checklist's last step in this browser.
  useEffect(() => {
    if (!searchLoading && !searchError && searchResults.length > 0) {
      recordSearchResults(searchQuery, searchResults.length);
    }
  }, [searchLoading, searchError, searchResults, searchQuery]);
  // The page that held it is gone: leaving it in Recently viewed, or as the
  // note the next visit (#844) or a pick of its Vault (#902) reopens, led
  // straight to "Note not found".
  const forgetDeletedNote = useCallback((vaultId: VaultId, slug: string) => {
    setRecentNotes((prev) =>
      prev.filter((item) => !(item.vaultId === vaultId && item.slug === slug)),
    );
    const last = getStoredLastNote();
    if (last?.vaultId === vaultId && last.slug === slug) {
      clearStoredLastNote();
    }
    forgetLastNoteForVault(vaultId, slug);
  }, []);

  const {
    noteActionDialog,
    noteActionError,
    noteActionInitialFolder,
    noteActionInitialName,
    noteActionInitialVaultId,
    openCreateDialog,
    openActionDialog,
    closeNoteActionDialog,
    handleCreateNote,
    restoreCreateDraft,
    handleRenameNote,
    handleMoveNote,
    handleArchiveNote,
    handleDeleteNote,
  } = useNoteActions({
    activeNote,
    vaults,
    refreshVault,
    setWriteNotice,
    onDemoRefusal: handleDemoRefusal,
    onNoteDeleted: forgetDeletedNote,
  });

  const { createNoteFromLink, foldersByVault } = useCreateFromLink({
    folderPathsByVault,
    dialogOpen: noteActionDialog !== null || searchOpen,
    openCreateDialog,
    setWriteNotice,
  });

  const resizingRef = useRef<{ startX: number; startWidth: number } | null>(
    null,
  );
  const topbarRef = useRef<HTMLElement | null>(null);
  const explorerScrollRef = useRef<HTMLElement | null>(null);
  // Back and Forward return to where the reader was (#844). The pane scrolls,
  // not the window, so the browser's own scroll restoration never sees it:
  // following a link from deep in a long note and pressing Back landed at
  // the top. Each history entry's position is kept for the session.
  const notePaneRef = useRef<HTMLElement | null>(null);
  // In Editing a pixel is not a place, since the editor estimates the height
  // of what it has not drawn, so the note page names the place there (#855).
  const paneScrollByEntryRef = useRef(
    new Map<string, { top: number; place: NotePlace | null }>(),
  );
  const notePlaceRef = useRef<NotePlaceHandle | null>(null);
  // The entries whose search has gone to its first match. The note page fills
  // it, and comes and goes itself (#972).
  const landedEntriesRef = useRef(new Set<string>());
  const lastEntryRef = useRef({ key: location.key, path: location.pathname });
  const returningRef = useRef(false);
  const navigationType = useNavigationType();
  // Layout effects, so that an entry is let go of in the commit that leaves it:
  // a frame later the next note, often shorter, has scrolled the pane, and that
  // was remembered as this entry's position (#855).
  useLayoutEffect(() => {
    const pane = notePaneRef.current;
    if (!pane) {
      return;
    }
    const entry = location.key;
    const positions = paneScrollByEntryRef.current;
    // A new entry in the same note, as for a search result in it, starts where
    // the pane already is, and may never scroll it. The entry before it is at
    // the top when it never did (#972).
    const last = lastEntryRef.current;
    if (
      navigationType !== "POP" &&
      last.key !== entry &&
      last.path === location.pathname
    ) {
      const kept = positions.get(last.key) ?? { top: 0, place: null };
      positions.set(last.key, kept);
      positions.set(entry, kept);
    }
    lastEntryRef.current = { key: entry, path: location.pathname };
    let frame = 0;
    const remember = () => {
      // The page is short while a note loads, which scrolls the pane too.
      if (returningRef.current) {
        return;
      }
      const position = {
        top: pane.scrollTop,
        place: positions.get(entry)?.place ?? null,
      };
      positions.set(entry, position);
      // The editor draws and measures what came into view after this event.
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        position.place = notePlaceRef.current?.read() ?? null;
      });
    };
    pane.addEventListener("scroll", remember, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      pane.removeEventListener("scroll", remember);
    };
  }, [location.key, location.pathname, navigationType]);
  useLayoutEffect(() => {
    const pane = notePaneRef.current;
    const saved = paneScrollByEntryRef.current.get(location.key);
    // A heading in the address has its own jump, which wins.
    if (navigationType !== "POP" || !pane || !saved || location.hash) {
      return;
    }
    if (saved.top === 0) {
      // Another note opens there. The same one stays where the pane is.
      pane.scrollTop = 0;
      return;
    }
    const { top: target, place } = saved;
    // The note is read after the route changes, so the pane is not yet tall
    // enough to scroll there: wait for it, and give up the moment the reader
    // scrolls, taps or types. By the pixel that wait is two seconds at most.
    // By place it lasts as long as the note takes to load: the frame the
    // editor appears in is the frame the place is back, and the two seconds
    // after it are for pictures and diagrams above to find their height.
    const patience = () => performance.now() + 2000;
    let deadline = patience();
    let arrived = false;
    let frame = 0;
    returningRef.current = true;
    const stop = () => {
      returningRef.current = false;
      cancelAnimationFrame(frame);
      pane.removeEventListener("wheel", stop);
      pane.removeEventListener("touchstart", stop);
      window.removeEventListener("pointerdown", stop, true);
      window.removeEventListener("keydown", stop, true);
    };
    const attempt = () => {
      const editor = place ? notePlaceRef.current?.returnTo(place) : undefined;
      if (editor === "loading" || editor === "there") {
        if (!arrived) {
          deadline = patience();
        }
        arrived = editor === "there";
        if (performance.now() > deadline) {
          stop();
          return;
        }
        frame = requestAnimationFrame(attempt);
        return;
      }
      const reachable = pane.scrollHeight - pane.clientHeight >= target;
      const late = performance.now() > deadline;
      // Home never grows back to a place its list was too long for: a change
      // of scope has cut the list to six since, and going to the bottom of
      // that is a jump to nowhere (#850).
      if (reachable || (late && location.pathname !== "/")) {
        pane.scrollTop = target;
      }
      if (reachable || late) {
        stop();
        return;
      }
      frame = requestAnimationFrame(attempt);
    };
    pane.addEventListener("wheel", stop, { passive: true });
    pane.addEventListener("touchstart", stop, { passive: true });
    // Capture: the editor keeps some of its presses to itself.
    window.addEventListener("pointerdown", stop, true);
    window.addEventListener("keydown", stop, true);
    frame = requestAnimationFrame(attempt);
    return stop;
    // Runs once per history entry; `location.hash` belongs to that entry.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [location.key, navigationType]);
  // Recently viewed remembers whether it is folded away; the design is
  // explicit that leaving it closed is a fine way to use the sidebar.
  const [recentCollapsed, setRecentCollapsed] = useState<boolean>(
    () => safeGetItem(RECENT_NOTES_COLLAPSED_KEY) === "1",
  );
  // The Scope zone remembers whether it is folded away, same as Recently
  // viewed. It starts folded (#530): its head already names the scope and
  // its state, and the accordion below lists the same Vaults, so unfolded by
  // default it said everything twice before the first folder appeared.
  const [scopeZoneCollapsed, setScopeZoneCollapsed] = useState<boolean>(
    () => safeGetItem(SCOPE_ZONE_COLLAPSED_KEY) !== "0",
  );
  const restoredExplorerScrollRef = useRef(false);
  const restoredLastNoteRef = useRef(false);
  // The `v` shortcut's keyboard-accessible route to the Scope zone/sheet
  // (#146). `scopeFocusRequestId` is a bare counter: bumping it asks
  // whichever surface is on screen to (re)focus its current scope row.
  // `scopeShortcutOriginRef` remembers where focus was before the zone/sheet
  // opened, so `Escape` without picking can give it back.
  const [scopeFocusRequestId, setScopeFocusRequestId] = useState(0);
  const scopeShortcutOriginRef = useRef<HTMLElement | null>(null);
  const [scopeLiveMessage, setScopeLiveMessage] = useState("");
  const announcedScopeRef = useRef<VaultScope | null>(null);
  const announcedScopeSlotRef = useRef(false);

  useEffect(() => {
    // Drafts only bridge an interrupted edit; drop ones older than a week.
    pruneNoteDrafts(7 * 24 * 60 * 60 * 1000);
  }, []);

  useEffect(() => {
    safeSetItem(DRAWER_OPEN_KEY, drawerOpen && isMobile ? "1" : "0");
  }, [drawerOpen, isMobile]);

  useEffect(() => {
    safeSetItem(SIDEBAR_WIDTH_KEY, String(sidebarWidth));
  }, [sidebarWidth]);

  useEffect(() => {
    safeSetItem(RECENT_NOTES_KEY, JSON.stringify(recentNotes));
  }, [recentNotes]);

  useEffect(() => {
    safeSetItem(EXPANDED_FOLDERS_KEY, JSON.stringify(expandedFolders));
  }, [expandedFolders]);

  useEffect(() => {
    const onOnline = () => setIsOnline(true);
    const onOffline = () => setIsOnline(false);

    window.addEventListener("online", onOnline);
    window.addEventListener("offline", onOffline);
    return () => {
      window.removeEventListener("online", onOnline);
      window.removeEventListener("offline", onOffline);
    };
  }, []);

  useEffect(() => {
    // Reset transient shell UI on navigation — an accepted effect→setState
    // pattern (the state is not derivable from render inputs alone).
    if (isMobile) {
      setDrawerOpen(false);
    }
    setActionsMenuOpen(false);
    setScopeSheetOpen(false);
  }, [location.pathname, isMobile]);

  useLayoutEffect(() => {
    const updateVisualViewportHeight = () => {
      setVisualViewportHeight(
        window.visualViewport?.height ?? window.innerHeight,
      );
    };

    updateVisualViewportHeight();
    window.addEventListener("resize", updateVisualViewportHeight);
    window.visualViewport?.addEventListener(
      "resize",
      updateVisualViewportHeight,
    );

    return () => {
      window.removeEventListener("resize", updateVisualViewportHeight);
      window.visualViewport?.removeEventListener(
        "resize",
        updateVisualViewportHeight,
      );
    };
  }, []);

  useLayoutEffect(() => {
    if (!isMobile) {
      setMobileDrawerTop(0);
      return;
    }

    const updateDrawerTop = () => {
      const nextTop = topbarRef.current?.getBoundingClientRect().bottom ?? 0;
      setMobileDrawerTop(Math.ceil(nextTop));
    };

    updateDrawerTop();

    const resizeObserver =
      "ResizeObserver" in window ? new ResizeObserver(updateDrawerTop) : null;
    if (topbarRef.current) {
      resizeObserver?.observe(topbarRef.current);
    }

    window.addEventListener("resize", updateDrawerTop);
    window.addEventListener("scroll", updateDrawerTop, { passive: true });
    window.visualViewport?.addEventListener("resize", updateDrawerTop);

    return () => {
      resizeObserver?.disconnect();
      window.removeEventListener("resize", updateDrawerTop);
      window.removeEventListener("scroll", updateDrawerTop);
      window.visualViewport?.removeEventListener("resize", updateDrawerTop);
    };
  }, [isMobile]);

  useEffect(() => {
    if (location.pathname === "/") {
      setActiveNote(null);
    }
  }, [location.pathname]);

  useEffect(() => {
    if (!activeNote) {
      return;
    }

    setRecentNotes((prev) => {
      const withoutCurrent = prev.filter(
        (item) =>
          !(
            item.vaultId === activeNote.vaultId && item.slug === activeNote.slug
          ),
      );
      const next: RecentNote[] = [
        { ...activeNote, viewedAt: Date.now() },
        ...withoutCurrent,
      ].slice(0, 12);
      return next;
    });
  }, [activeNote]);

  useEffect(() => {
    if (!activeNote) {
      return;
    }
    safeSetItem(
      LAST_NOTE_KEY,
      JSON.stringify({ vaultId: activeNote.vaultId, slug: activeNote.slug }),
    );
    // The same note again, filed under its own Vault: the landing redirect
    // above needs one note, a scope switch needs one per Vault.
    rememberLastNoteForVault(activeNote.vaultId, activeNote.slug);
  }, [activeNote]);

  useEffect(() => {
    // The restore is for a visit that starts on "/". One that started on a
    // note and comes to "/" later asked for the notes list, by the wordmark
    // or after a delete, and used to be sent back to the note it had just
    // left, or to the one it had just deleted (#844).
    if (!restoredLastNoteRef.current && location.pathname !== "/") {
      restoredLastNoteRef.current = true;
    }
    if (restoredLastNoteRef.current || location.pathname !== "/") {
      return;
    }
    // Discovery still in flight means `vaults` is a temporary `[]`, which
    // would read as "the stored Vault is gone" for every stored note. Wait for
    // the real list before judging it. A failed discovery leaves the same
    // `[]` behind it, and judging that would forget the note over a network
    // error (#333): wait for a discovery that actually answered, which the
    // Try again action or the revision stream's reconnect delivers.
    if (
      vaultsLoading ||
      collectionReadState === "loading" ||
      collectionReadState === "error"
    ) {
      return;
    }
    restoredLastNoteRef.current = true;
    // Malformed or pre-#137 slug-only stored state resolves to null and is
    // ignored, same as before.
    const last = getStoredLastNote();
    if (!last) {
      return;
    }
    // A Vault that has left the collection cannot be restored into: the note
    // route resolves to "Vault definition was not found", and because the
    // landing redirect runs again on every visit, the reader is pinned to that
    // error with no way back short of editing the URL. Forget it instead.
    if (!vaults.some((vault) => vault.vault_id === last.vaultId)) {
      clearStoredLastNote();
      return;
    }
    navigate(
      `/v/${encodeURIComponent(last.vaultId)}/n/${encodeURIComponent(last.slug)}`,
      { replace: true },
    );
  }, [collectionReadState, location.pathname, navigate, vaults, vaultsLoading]);

  useEffect(() => {
    // A departed Vault's remembered note is unusable for the same reason the
    // landing restore forgets one: the note route answers "Vault definition
    // was not found". Dropping it here also keeps the map from holding an
    // entry per Vault ever connected. An empty browsing list is never
    // evidence of that — a broken registry and a paused-everything
    // collection both produce one — so it forgets nothing at all rather than
    // everything.
    if (
      vaultsLoading ||
      collectionReadState === "error" ||
      hasRegistryRecovery ||
      vaults.length === 0
    ) {
      return;
    }
    pruneStoredLastNotesByVault(vaults.map((vault) => vault.vault_id));
  }, [collectionReadState, hasRegistryRecovery, vaults, vaultsLoading]);

  // Narrowing the browsing scope to one Vault carries the reader with it: the
  // note that Vault was last left on comes back, the same restore the landing
  // redirect does on a fresh load, and a Vault with nothing remembered lands
  // on the empty state rather than leaving the previous Vault's note on
  // screen. Only from a note page — a scope pick made in Settings, on the
  // Graph or in Statistics is a filter, not a request to go and read
  // something. Widening back to `all` moves nobody: it adds Vaults to what is
  // listed, it does not choose one. Nor does picking the Vault the address is
  // already in, which the open note cannot tell: there is none while a note
  // loads or after its read failed (#902).
  const handleScopeChange = useCallback(
    (next: VaultScope) => {
      setScope(next);
      if (
        next === scope ||
        next === "all" ||
        addressedVaultId === next ||
        !onNoteRoute
      ) {
        return;
      }
      const slug = getStoredLastNoteForVault(next);
      if (!slug) {
        // Nothing is open any more, so nothing should be restored: forgetting
        // the landing note keeps the empty state on screen both now (the
        // landing redirect finds nothing to put back) and after a reload,
        // which would otherwise return the note of the Vault just left while
        // the selector still reads the new one.
        clearStoredLastNote();
        navigate("/");
        return;
      }
      navigate(`/v/${encodeURIComponent(next)}/n/${encodeURIComponent(slug)}`);
    },
    [addressedVaultId, navigate, onNoteRoute, scope, setScope],
  );

  const handleScopeZoneCollapsedChange = useCallback((next: boolean) => {
    setScopeZoneCollapsed(next);
    safeSetItem(SCOPE_ZONE_COLLAPSED_KEY, next ? "1" : "0");
  }, []);

  // Give focus back to wherever `v` was pressed (#146) — read once, then
  // cleared, so a later `Escape` with no shortcut in flight is a no-op.
  const restoreScopeFocusOrigin = useCallback(() => {
    const origin = scopeShortcutOriginRef.current;
    scopeShortcutOriginRef.current = null;
    origin?.focus();
  }, []);

  // `v` — the keyboard route to the Scope zone/sheet (#146). Wide, it
  // unfolds the zone for good and focuses the current row; narrow, it opens
  // the sheet with focus on the current row. Pressing it again while already
  // open just re-homes focus — harmless, not a toggle.
  const handleScopeShortcut = useCallback(() => {
    if (vaults.length <= 1) {
      return;
    }
    const activeElement =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    // A repeat `v` press while focus already sits on a scope row (wide) or
    // inside the sheet (narrow) must stay harmless — it must not clobber the
    // origin with the row itself, or `Escape` would "restore" focus to where
    // it already is instead of back to wherever `v` was first pressed.
    const alreadyInScopeUi =
      activeElement?.closest(".scope-zone, .scope-sheet") != null;
    if (isMobile) {
      setScopeSheetOpen((prev) => {
        if (!prev && !alreadyInScopeUi) {
          scopeShortcutOriginRef.current = activeElement;
        }
        return true;
      });
    } else {
      if (!alreadyInScopeUi) {
        scopeShortcutOriginRef.current = activeElement;
      }
      handleScopeZoneCollapsedChange(false);
    }
    setScopeFocusRequestId((id) => id + 1);
  }, [vaults.length, isMobile, handleScopeZoneCollapsedChange]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      // The sign-in page is over the app, and nothing in it is on screen.
      if (isAppCovered()) {
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        // The editor took the key for a link around the selection: one
        // press does one thing (#844).
        if (event.defaultPrevented) {
          return;
        }
        event.preventDefault();
        setSearchOpen(true);
        return;
      }

      if (
        (event.ctrlKey || event.metaKey) &&
        event.key.toLowerCase() === "n" &&
        writeEnabled &&
        !isEditableTarget(event.target)
      ) {
        // Works in installed/standalone PWA contexts; harmless where the
        // browser reserves the shortcut.
        event.preventDefault();
        openCreateDialog("");
        return;
      }

      if (event.key === "/" && !isEditableTarget(event.target)) {
        event.preventDefault();
        setSearchOpen(true);
        return;
      }

      // Escape closes the "…" menu like any other popover (#530); it used
      // to stay open behind whatever the next key opened.
      if (event.key === "Escape" && actionsMenuOpen) {
        setActionsMenuOpen(false);
        return;
      }

      // `e` opens the editor on the open note (#530), the key the Edit
      // button shows. Bare key only, outside any field or open dialog.
      if (
        event.key.toLowerCase() === "e" &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        writeEnabled &&
        onNoteRoute &&
        !isEditableTarget(event.target) &&
        !noteActionDialog &&
        !searchOpen &&
        !actionsMenuOpen &&
        !help.isOpen &&
        // The scope sheet, the heading sheet and the theme menu hold focus
        // inside a dialog or menu; `e` there is for them, not the editor.
        !(
          event.target instanceof Element &&
          event.target.closest('[role="dialog"], [role="menu"]')
        )
      ) {
        event.preventDefault();
        setEditRequestId((prev) => prev + 1);
        return;
      }

      if (
        event.key.toLowerCase() === "v" &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        !isEditableTarget(event.target) &&
        !noteActionDialog &&
        !searchOpen &&
        !actionsMenuOpen
      ) {
        event.preventDefault();
        handleScopeShortcut();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    openCreateDialog,
    setSearchOpen,
    writeEnabled,
    handleScopeShortcut,
    noteActionDialog,
    searchOpen,
    actionsMenuOpen,
    onNoteRoute,
    help.isOpen,
  ]);

  // The shell's polite scope live region (#146): announces the scope name
  // the instant a pick lands, then its count-or-condition in the same
  // breath if already known, or as a short second sentence once it resolves
  // — never a value that is not yet known.
  const scopeSlotDescription = vaultProjection.describeScope(scope);

  useEffect(() => {
    // Discovery still in flight means `vaults` is a temporary `[]`, not a
    // real "zero Vaults" answer — announcing off it would read a value the
    // shell does not actually have yet. Wait it out.
    if (vaultsLoading || announcedScopeRef.current === scope) {
      return;
    }
    // The baseline scope discovery lands with, on mount, is not a pick —
    // record it silently so the first genuine scope change is the first
    // announcement.
    const isInitialBaseline = announcedScopeRef.current === null;
    announcedScopeRef.current = scope;
    if (isInitialBaseline) {
      announcedScopeSlotRef.current = Boolean(scopeSlotDescription);
      return;
    }
    const name = scopeName(scope, vaults);
    if (scopeSlotDescription) {
      announcedScopeSlotRef.current = true;
      setScopeLiveMessage(`${name}. ${scopeSlotDescription}`);
    } else {
      announcedScopeSlotRef.current = false;
      setScopeLiveMessage(name);
    }
    // Only a genuine scope change (or discovery finally landing) should
    // restart the announcement; `vaults` and `scopeSlotDescription` are read
    // for their value at that moment, not watched for their own updates
    // (the effect below owns that).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scope, vaultsLoading]);

  useEffect(() => {
    if (
      vaultsLoading ||
      announcedScopeSlotRef.current ||
      !scopeSlotDescription
    ) {
      return;
    }
    announcedScopeSlotRef.current = true;
    setScopeLiveMessage(scopeSlotDescription);
  }, [scopeSlotDescription, vaultsLoading]);

  useEffect(() => {
    const onPointerMove = (event: PointerEvent) => {
      const state = resizingRef.current;
      if (!state) {
        return;
      }
      const delta = event.clientX - state.startX;
      const next = clampSidebarWidth(state.startWidth + delta);
      setSidebarWidth(next);
    };

    const onPointerUp = () => {
      resizingRef.current = null;
      document.body.classList.remove("resizing");
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);

    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, []);

  // Before the passive effects: the explorer scrolls to the open note in one of
  // those, and that has to be the last word over the position kept from last
  // time (#847).
  useLayoutEffect(() => {
    if (restoredExplorerScrollRef.current || !tree) {
      return;
    }
    const container = explorerScrollRef.current;
    if (!container) {
      return;
    }
    const stored = getStoredNumber(EXPLORER_SCROLL_TOP_KEY, 0, 0, 1_000_000);
    container.scrollTop = stored;
    restoredExplorerScrollRef.current = true;
  }, [tree]);

  // The scope-change motion policy (#147): the explorer returns to the top
  // the instant the browsing scope changes — never on mount (the restore
  // effect above owns that) and never on the accordion's own unfold, which
  // deliberately never touches scope.
  const previousScopeRef = useRef(scope);
  useEffect(() => {
    if (previousScopeRef.current === scope) {
      return;
    }
    previousScopeRef.current = scope;
    const container = explorerScrollRef.current;
    if (container) {
      container.scrollTop = 0;
    }
  }, [scope]);

  const copyNoteLink = useCallback(async () => {
    if (!activeNote) {
      return;
    }
    // The address alone: a note reached from search carries `?q=` and `?m=`
    // for its match navigator, which a link handed to someone else should
    // not replay (#530). The router's own path, so it holds under a memory
    // router too.
    // Said out loud: the menu closed and nothing showed whether the copy
    // had happened (#844).
    const copied = await copyText(
      `${window.location.origin}${location.pathname}`,
    );
    setWriteNotice(
      copied
        ? "Copied the link to this note."
        : "Could not copy the link. Copy it from the address bar instead.",
    );
  }, [activeNote, location.pathname, setWriteNotice]);
  const copyPageContent = useCallback(async () => {
    if (!activeNote) {
      return;
    }
    const copied = await copyText(activeNote.exportContent ?? "");
    setWriteNotice(
      copied ? "Copied the note's text." : "Could not copy the note's text.",
    );
  }, [activeNote, setWriteNotice]);
  const downloadMarkdown = useCallback(() => {
    if (!activeNote) {
      return;
    }
    const url = `/api/v1/vaults/${encodeURIComponent(activeNote.vaultId)}/notes/${encodeURIComponent(activeNote.slug)}/download`;
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.setAttribute("download", "");
    anchor.style.display = "none";
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
  }, [activeNote]);

  return (
    <div
      className={`app-shell ${drawerOpen ? "drawer-open" : ""}`}
      style={
        {
          "--mobile-drawer-top": `${mobileDrawerTop}px`,
          "--visual-viewport-height": `${Math.round(visualViewportHeight)}px`,
          "--sidebar-width": `${sidebarWidth}px`,
        } as CSSProperties
      }
    >
      <AppTopbar
        // Off the note route the last note is still remembered (for the
        // landing redirect) but is not what is on screen (#530).
        activeNote={onNoteRoute ? activeNote : null}
        pageName={pageName(location.pathname)}
        currentHeading={currentHeading}
        tocHeadings={onNoteRoute ? noteHeadings : []}
        onJumpToHeading={(id) =>
          // Replace, like the desktop TOC's own jump: a heading pick is not
          // a page the reader wants Back to return through.
          navigate(
            `${location.pathname}${location.search}#${encodeURIComponent(id)}`,
            { replace: true },
          )
        }
        vaults={vaults}
        scope={scope}
        writeEnabled={writeEnabled}
        isMobile={isMobile}
        isOnline={isOnline}
        actionsMenuOpen={actionsMenuOpen}
        topbarRef={topbarRef}
        theme={theme}
        onToggleDrawer={() => setDrawerOpen((prev) => !prev)}
        onOpenSearch={() => setSearchOpen(true)}
        onToggleActionsMenu={() => setActionsMenuOpen((prev) => !prev)}
        onCloseActionsMenu={() => setActionsMenuOpen(false)}
        onCopyPageContent={() => void copyPageContent()}
        onCopyNoteLink={() => void copyNoteLink()}
        onDownloadMarkdown={() => downloadMarkdown()}
        onRenameNote={() => openActionDialog("rename")}
        onMoveNote={() => openActionDialog("move")}
        onArchiveNote={() => openActionDialog("archive")}
        onDeleteNote={() => openActionDialog("delete")}
        onSetTheme={setTheme}
        helpOpen={help.isOpen}
        onToggleHelp={() => (help.isOpen ? help.closeHelp() : help.openHelp())}
        onScopeChange={handleScopeChange}
        viewingVaultId={activeNote?.vaultId}
        vaultNoteCounts={vaultNoteCounts}
        scopeSheetOpen={scopeSheetOpen}
        onToggleScopeSheet={() =>
          setScopeSheetOpen((prev) => {
            const next = !prev;
            if (next) {
              scopeShortcutOriginRef.current =
                document.activeElement instanceof HTMLElement
                  ? document.activeElement
                  : null;
            }
            return next;
          })
        }
        onCloseScopeSheet={() => setScopeSheetOpen(false)}
        scopeFocusRequestId={scopeFocusRequestId}
        onRestoreScopeFocus={restoreScopeFocusOrigin}
        demoMode={demoMode}
      />

      <div className="visually-hidden" aria-live="polite" aria-atomic="true">
        {scopeLiveMessage}
      </div>

      {/* The opt-in update check's banner (#425), an admin's: it reads the
          settings response, which nobody else gets. */}
      {serverSettingsEnabled && !demoMode ? <UpdateBanner /> : null}

      {/* A report of what just happened ("Moved to trash", "Tidied on
          save"), so it floats in the bottom corner: as a strip above the
          page it pushed everything down, and back up when dismissed (#844,
          chosen 2026-12-23). Warnings that need an action stay in the note. */}
      <WriteNotice
        warnings={visibleWriteWarnings}
        notice={writeNotice}
        onDismiss={() => {
          dismissWriteNotice();
          if (visibleWriteWarnings.length > 0) dismissWarnings();
        }}
      />

      <div className="app-layout">
        <ExplorerPane
          explorerScrollRef={explorerScrollRef}
          drawerOpen={drawerOpen}
          isMobile={isMobile}
          writeEnabled={writeEnabled}
          settingsEnabled={settingsEnabled}
          onCreateNoteInFolder={openCreateDialog}
          locationPathname={location.pathname}
          recentNotes={
            // With no Vault left, the sidebar cannot tell a list still on its
            // way from one that is empty.
            collectionReadState === "empty" && !hasRegistryRecovery
              ? []
              : recentNotes
          }
          modifiedNotes={modifiedNotes}
          modifiedNotesTotal={modifiedNotesTotal}
          moreModifiedNotesLinkState={changedRows.linkState}
          modifiedNotesPartial={modifiedNotesPartial}
          modifiedNotesMissingVaults={modifiedNotesMissingVaults}
          modifiedNotesError={modifiedNotesError}
          onRetryModifiedNotes={() => {
            void loadModifiedNotes();
          }}
          loadingTree={loadingTree}
          treeError={treeError}
          treePartial={treePartial}
          treeMissingVaults={treeMissingVaults}
          tree={tree}
          vaultTrees={vaultTrees}
          expandedFolders={expandedFolders}
          recentCollapsed={recentCollapsed}
          onRecentCollapsedChange={(next) => {
            setRecentCollapsed(next);
            safeSetItem(RECENT_NOTES_COLLAPSED_KEY, next ? "1" : "0");
          }}
          vaults={vaults}
          scope={scope}
          onScopeChange={handleScopeChange}
          viewingVaultId={activeNote?.vaultId}
          vaultNoteCounts={vaultNoteCounts}
          scopeZoneCollapsed={scopeZoneCollapsed}
          onScopeZoneCollapsedChange={handleScopeZoneCollapsedChange}
          scopeFocusRequestId={scopeFocusRequestId}
          onRestoreScopeFocus={restoreScopeFocusOrigin}
          startupProgress={deriveStartupProgress(startupStatus)}
          onExpandedFoldersChange={setExpandedFolders}
          onCloseDrawer={() => setDrawerOpen(false)}
          onRefreshTree={() => {
            void loadTree();
            void loadModifiedNotes();
          }}
          onScrollTopChange={(current) => {
            safeSetItem(EXPLORER_SCROLL_TOP_KEY, String(current));
          }}
          demoMode={demoMode}
          onToggleHelp={() =>
            help.isOpen ? help.closeHelp() : help.openHelp()
          }
          sections={sidebarSections}
        />

        {!isMobile ? (
          <div
            className="sidebar-resizer"
            role="separator"
            aria-orientation="vertical"
            aria-label="Sidebar width"
            aria-valuenow={sidebarWidth}
            aria-valuemin={220}
            aria-valuemax={420}
            tabIndex={0}
            onPointerDown={(event) => {
              resizingRef.current = {
                startX: event.clientX,
                startWidth: sidebarWidth,
              };
              document.body.classList.add("resizing");
            }}
            onKeyDown={(event) => {
              const step = event.shiftKey ? 20 : 5;
              if (event.key === "ArrowRight") {
                event.preventDefault();
                setSidebarWidth((w) => clampSidebarWidth(w + step));
              } else if (event.key === "ArrowLeft") {
                event.preventDefault();
                setSidebarWidth((w) => clampSidebarWidth(w - step));
              } else if (event.key === "Home") {
                event.preventDefault();
                setSidebarWidth(220);
              } else if (event.key === "End") {
                event.preventDefault();
                setSidebarWidth(420);
              }
            }}
          />
        ) : null}

        <main
          ref={notePaneRef}
          className={`note-pane${location.pathname === "/graph" ? " graph-host" : ""}`}
        >
          <Routes>
            <Route
              path="/"
              element={
                vaultsLoading ||
                collectionReadState ===
                  "loading" ? null : collectionReadState === "error" ? (
                  // Discovery failed and nothing is known about the
                  // collection: never the zero-Vault state, which would tell
                  // the reader their Vaults are gone (#333).
                  <VaultsUnavailableState
                    message={collectionError ?? "Could not load your Vaults."}
                    onTryAgain={() => void loadVaults()}
                  />
                ) : registryRecovery ? (
                  <BrokenStartState
                    message={registryRecovery.message}
                    onTryAgain={() => void loadVaults()}
                  />
                ) : // The sidebar's link asked for the list, which the
                // checklist has no room for (#850).
                showFirstRun && !changedRows.linked ? (
                  <FirstRunChecklist
                    vaults={vaults}
                    onVaultCreated={() => void loadVaults()}
                    onAddGitVault={() =>
                      navigate("/settings", {
                        state: { openVaultCreation: true },
                      })
                    }
                    onOpenSearch={() => setSearchOpen(true)}
                  />
                ) : vaults.length === 0 ? (
                  <ZeroVaultState
                    demoMode={demoMode && !isVisitor}
                    isAdmin={amAdmin !== false}
                    hasPaused={allVaults.length > 0}
                    managesOthers={unreadableVaults.length > 0}
                    onAddVault={() =>
                      navigate("/settings", {
                        state: { openVaultCreation: true },
                      })
                    }
                  />
                ) : (
                  <HomePage
                    vaults={vaults}
                    scope={scope}
                    noteCounts={vaultNoteCounts}
                    modifiedNotes={modifiedNotes}
                    modifiedNotesTotal={modifiedNotesTotal}
                    modifiedNotesError={modifiedNotesError}
                    moreModifiedNotesError={moreModifiedNotesError}
                    changedRows={changedRows}
                    onRetryMoreModifiedNotes={() => {
                      void loadMoreModifiedNotes();
                    }}
                    recentNotes={recentNotes}
                    writeEnabled={writeEnabled}
                    onNewNote={() => openCreateDialog("")}
                    onOpenSearch={() => setSearchOpen(true)}
                    sections={sidebarSections}
                  />
                )
              }
            />
            <Route
              path="/stats"
              element={
                hasRegistryRecovery ? (
                  <Navigate to="/" replace />
                ) : (
                  <StatsPage />
                )
              }
            />
            <Route
              path="/graph"
              element={
                hasRegistryRecovery ? (
                  <Navigate to="/" replace />
                ) : (
                  <GraphPage />
                )
              }
            />
            <Route
              path="/settings"
              element={
                // `demoMode` defaults to `false` until Vault discovery's
                // fetch resolves — same transient gap the "/" route below
                // already guards against zero-Vault vs. broken-registry.
                // Rendering `null` through that gap keeps a demo visitor who
                // opens this route directly (bookmark, shared link, reload)
                // from ever seeing SettingsPage begin its own mount, even
                // for one frame (#152).
                vaultsLoading ||
                (demoMode && visiting === null) ? null : (demoMode &&
                    !isVisitor) ||
                  hasRegistryRecovery ? (
                  // A demo with nobody picked has no Settings, and neither
                  // has its server (#152). Silent: no explanation, just back
                  // to the ordinary workspace.
                  <Navigate to="/" replace />
                ) : (
                  <SettingsPage
                    vaults={vaults}
                    card={{ show: setWriteNotice, close: dismissWriteNotice }}
                    onRestoreCreateDraft={(
                      targetVaultId,
                      folder,
                      name,
                      content,
                    ) =>
                      restoreCreateDraft(
                        targetVaultId,
                        folder ? `${folder}/${name}` : name,
                        content,
                      )
                    }
                  />
                )
              }
            />
            <Route
              path="/v/:vaultId/n/:slug"
              element={
                hasRegistryRecovery ? (
                  <Navigate to="/" replace />
                ) : (
                  <NotePage
                    noteWidth={noteWidth}
                    onActiveNoteChange={setActiveNote}
                    onCurrentHeadingChange={setCurrentHeading}
                    onHeadingsChange={setNoteHeadings}
                    onTagSelect={openSearchForTag}
                    propertiesCollapsedStorageKey={
                      NOTE_PROPERTIES_COLLAPSED_KEY
                    }
                    vaultRevision={vaultRevision}
                    writeEnabled={writeEnabled}
                    readOnlyVault={writeRefused}
                    onCreateNoteFromLink={(...asked) =>
                      void createNoteFromLink(...asked)
                    }
                    editRequestId={editRequestId}
                    onWriteNotice={setWriteNotice}
                    onDemoRefusal={handleDemoRefusal}
                    demoMode={demoMode}
                    noteCandidates={noteCandidates}
                    vaults={vaults}
                    placeRef={notePlaceRef}
                    landedEntriesRef={landedEntriesRef}
                  />
                )
              }
            />
            {/* Any other address — a stale bookmark, a pre-#137 `/n/:slug`
                link, a typo — says so rather than leaving the pane empty
                (#339). */}
            <Route
              path="*"
              element={<NotFoundState onGoHome={() => navigate("/")} />}
            />
            {/* The server sends these to the front page of a demo. A service
                worker answers before it can. */}
            {["/sign-in", "/setup", "/invite", "/reset", "/auth/callback"].map(
              (path) => (
                <Route
                  key={path}
                  path={path}
                  element={
                    demoMode ? (
                      <Navigate to="/" replace />
                    ) : vaultsLoading ? null : (
                      <NotFoundState onGoHome={() => navigate("/")} />
                    )
                  }
                />
              ),
            )}
          </Routes>
        </main>
      </div>

      {isMobile && drawerOpen ? (
        <button
          className="drawer-backdrop"
          aria-label="Close explorer"
          onClick={() => setDrawerOpen(false)}
        />
      ) : null}

      {searchOpen ? (
        <SearchDialog
          query={searchQuery}
          includeContent={searchIncludeContent}
          loading={searchLoading}
          error={searchError}
          results={searchResults}
          closeMatch={searchCloseMatch}
          partial={searchPartial}
          missingVaultNames={searchMissingVaultNames}
          participants={searchParticipants}
          initialVaultFilter={searchInitialVaultFilter}
          vaults={vaults}
          scope={scope}
          inputRef={searchInputRef}
          startupStatus={startupStatus}
          modelSetupError={modelSetupError}
          onRetryModelSetup={amAdmin === false ? null : onRetryModelSetup}
          demoMode={demoMode}
          onClose={() => setSearchOpen(false)}
          onQueryChange={setSearchQuery}
          onIncludeContentChange={setSearchIncludeContent}
          onSelect={(selection) => {
            // The query stays: reopening search shows the same results, so
            // the next one down is a keystroke away instead of a retype. It
            // opens selected, and typing replaces it (#844).
            setSearchOpen(false);
            const params = new URLSearchParams();
            if (selection.query) {
              params.set("q", selection.query);
            }
            if (selection.matchKind) {
              params.set("m", selection.matchKind);
            }
            const suffix = params.toString();
            navigate(
              `/v/${encodeURIComponent(selection.vaultId)}/n/${selection.slug}${suffix ? `?${suffix}` : ""}`,
            );
          }}
        />
      ) : null}

      {noteActionDialog ? (
        <NoteActionsDialog
          kind={noteActionDialog}
          error={noteActionError}
          vaults={dialogVaults}
          folderPathsByVault={
            noteActionInitialName === undefined
              ? folderPathsByVault
              : foldersByVault
          }
          initialVaultId={noteActionInitialVaultId}
          initialFolder={noteActionInitialFolder}
          initialName={noteActionInitialName}
          // The file's name, which is what a rename changes; a note's
          // displayed title can come from its first heading instead.
          noteTitle={
            activeNote?.relativePath.split("/").pop()?.replace(/\.md$/i, "") ??
            ""
          }
          noteFolder={
            activeNote?.relativePath.split("/").slice(0, -1).join("/") ?? ""
          }
          onClose={closeNoteActionDialog}
          onCreate={(targetVaultId, relativePath) =>
            void handleCreateNote(targetVaultId, relativePath)
          }
          onRename={(newTitle) => void handleRenameNote(newTitle)}
          onMove={(targetFolder) => void handleMoveNote(targetFolder)}
          onArchive={() => void handleArchiveNote()}
          onDelete={() => void handleDeleteNote()}
        />
      ) : null}
    </div>
  );
}

/** The workspace mounted on its own, without the startup gate above it. The
 * gate needs the same collection state to decide whether a broken registry
 * should stop it locking the workspace (#150); both read it from the one
 * collection client (#198), so neither has to hand it to the other. */
export function VaultApp({
  startupStatus,
  onRetryModelSetup,
}: {
  startupStatus: StartupStatus | null;
  onRetryModelSetup: () => void;
}) {
  return (
    <VaultWorkspace
      startupStatus={startupStatus}
      onRetryModelSetup={onRetryModelSetup}
    />
  );
}

/** The Scope zone's own reading of the shrunk startup gate's progress
 * (#150): `undefined` outside `downloading`/`scanning`/`indexing`, since every
 * other state already renders the ordinary aggregate slot. `downloading` only
 * reaches here once the gate has stepped aside, which is a model re-download
 * (a retry after a failed setup): without this slot it ran invisibly (#339). */
function deriveStartupProgress(
  status: StartupStatus | null,
): StartupProgress | undefined {
  if (status?.state === "downloading") {
    const percent = status.percent ?? null;
    return {
      label:
        status.step === "connect"
          ? "Connecting to the search model"
          : percent === null
            ? "Downloading search model"
            : `Downloading search model ${percent}%`,
      percent,
      eta: null,
    };
  }
  if (status?.state === "scanning") {
    return { label: "Scanning", percent: null, eta: null };
  }
  if (status?.state === "indexing") {
    const eta = formatEtaSeconds(status.eta_seconds);
    return {
      label: eta
        ? `Indexing ${status.percent}%, ${eta}`
        : `Indexing ${status.percent}%`,
      percent: status.percent,
      eta,
    };
  }
  return undefined;
}

/** The index ETA in the coarsest unit that still says something true: a
 * second-by-second countdown on an estimate this noisy would read as more
 * precision than the number has. `null` when the backend has none yet. */
function formatEtaSeconds(seconds: number | undefined): string | null {
  if (seconds === undefined || seconds <= 0) {
    return null;
  }
  if (seconds < 60) {
    return "under a minute left";
  }
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) {
    return `${minutes}m left`;
  }
  return `${Math.round(minutes / 60)}h left`;
}

/** Before a page that does not know whose it is asks again. */
const ASK_WHO_AGAIN_MS = 5000;

/** Once it is known who is signed in: a page that did not know its person is
 * theirs, with every draft that names nobody (#1062). */
function claimApp(): void {
  takeAppPerson();
  claimDrafts();
}

export function App() {
  // Bumped to start the whole app over after signing in: the remount drops
  // every refusal the app had cached, since the collection store starts over
  // once its last subscriber leaves.
  const [session, setSession] = useState(0);
  // Set once this browser is somebody else's. The app is taken off the screen
  // first, which writes out what its person typed last, and then the page
  // loads again, since a save or a read still on its way would go on as
  // theirs (#1062).
  const [isSomeoneElses, setIsSomeoneElses] = useState(false);
  // Plain HTTP the server refuses, whatever the page asks: from outside, or
  // from everywhere.
  const [needsHttps, setNeedsHttps] = useState<"outside" | "everywhere">();
  useLayoutEffect(() => {
    onHttpsNeeded((everywhere) =>
      setNeedsHttps(everywhere ? "everywhere" : "outside"),
    );
    return () => onHttpsNeeded(null);
  }, []);
  const navigate = useNavigate();
  const giveUpIfSomeoneElses = useCallback(() => {
    const given = isSomeoneElseSignedIn();
    if (given) {
      setIsSomeoneElses(true);
    }
    return given;
  }, []);
  const startOver = () => {
    if (giveUpIfSomeoneElses()) {
      return;
    }
    claimApp();
    noteSignedIn();
    setSession((current) => current + 1);
  };
  // The addresses a one-time link opens, which nobody is signed in for, the one
  // of the sign-in page, and the one the outside sign-in service sends a browser
  // back to.
  const { pathname } = useLocation();
  const onLink = [
    "/setup",
    "/invite",
    "/reset",
    SIGN_IN_PATH,
    SERVICE_PATHS.callback,
  ].includes(pathname);
  useEffect(() => {
    // The link is done with before the page loads again.
    if (isSomeoneElses && !onLink) {
      reloadByItself();
    }
  }, [isSomeoneElses, onLink]);
  if (needsHttps) {
    return (
      <HelpProvider signedOut>
        <HttpsNeededPage from={needsHttps} />
      </HelpProvider>
    );
  }
  if (isSomeoneElses) {
    return null;
  }
  const app = (
    <AppSession
      key={session}
      onStartOver={startOver}
      giveUpIfSomeoneElses={giveUpIfSomeoneElses}
    />
  );
  if (!onLink) {
    return app;
  }
  const leave = () => void navigate("/", { replace: true });
  const enter = () => {
    startOver();
    leave();
  };
  return (
    <HelpProvider signedOut>
      {pathname === "/setup" ? (
        <SetupRoute demo={app} onSignedIn={enter} />
      ) : pathname === "/invite" ? (
        <InviteRoute demo={app} onSignedIn={enter} onLeave={leave} />
      ) : pathname === "/reset" ? (
        <ResetRoute demo={app} onSignedIn={enter} onLeave={leave} />
      ) : pathname === SIGN_IN_PATH ? (
        <SignInRoute demo={app} onSignedIn={enter} />
      ) : (
        <ServiceReturnRoute
          onSignedIn={(to) => {
            startOver();
            void navigate(to, { replace: true });
          }}
          onLeave={(to, said) =>
            void navigate(to, { replace: true, state: { left: said } })
          }
        />
      )}
    </HelpProvider>
  );
}

function AppSession({
  onStartOver,
  giveUpIfSomeoneElses,
}: {
  onStartOver: () => void;
  /** Take the app off the screen once this browser is somebody else's, and say
   * whether it is. */
  giveUpIfSomeoneElses: () => boolean;
}) {
  const navigate = useNavigate();
  // Who refused: Hatchdoor, answered by its sign-in page, or a sign-in proxy
  // in front of it, answered by the sign-in prompt (#812).
  const [authRefusal, setAuthRefusal] = useState<AuthRefusal | null>(null);
  const authRequired = authRefusal !== null;
  // An edit that is not in the Vault yet stays mounted under the sign-in page,
  // hidden, for the one person who was writing it.
  const [kept, setKept] = useState<KeptEdit | null>(null);
  // The first refusal decides that. Later ones find the page under it with
  // nothing focused any more, and would let the edit go.
  const refused = useRef(false);
  const amAdmin = useAmAdmin();
  const collection = useVaultCollection();
  const hasRegistryRecovery = Boolean(collection.recovery);
  // Only a discovery that answered can say there are no Vaults; a failed one
  // (`readState` "error") knows nothing either way.
  const hasNoVaults =
    !collection.loading &&
    collection.readState === "empty" &&
    !hasRegistryRecovery;
  // The startup route is neither useful nor permitted to poll while the
  // workspace is a zero-Vault or broken-registry recovery surface (#150).
  // Resolve the collection first so either condition can win before a model
  // step ever has a chance to gate the page.
  const startup = useStartupStatus(
    !collection.loading && !hasRegistryRecovery && !hasNoVaults,
  );

  // ADR-55: a demo may count its visits. Only a demo asks, once discovery
  // has said it is one, and the loader asks once per page load.
  useEffect(() => {
    if (collection.demoMode) {
      void loadDemoAnalytics();
    }
  }, [collection.demoMode]);

  // Learn whose app this is while it can still be asked: once the sign-in has
  // ended, an edit is kept for that person only. Asked at every page load, for
  // a browser that signed in at another address of this Hatchdoor and for a
  // person who was renamed. Nothing can be typed on a page that does not know
  // yet, so it goes on asking until it does, or the sign-in page takes over.
  // A demo says whom its visitors look around as, or that it is nobody.
  useEffect(() => {
    if (collection.loading) {
      return;
    }
    let gone = false;
    let again: number | undefined;
    const ask = async () => {
      const session = await readSession();
      if (gone) {
        return;
      }
      if (session?.state === "signed_in") {
        if (!giveUpIfSomeoneElses()) {
          claimApp();
        }
      } else if (
        collection.demoMode
          ? !isVisitingKnown()
          : appPerson() === null && !refused.current
      ) {
        again = window.setTimeout(() => void ask(), ASK_WHO_AGAIN_MS);
      }
    };
    void ask();
    return () => {
      gone = true;
      window.clearTimeout(again);
    };
  }, [collection.loading, collection.demoMode, giveUpIfSomeoneElses]);

  // Another tab can sign somebody else in, and nothing is refused then. A
  // phone that had put this page to sleep tells it only by showing it again.
  useEffect(() => {
    const look = () => void giveUpIfSomeoneElses();
    window.addEventListener("storage", look);
    document.addEventListener("visibilitychange", look);
    return () => {
      window.removeEventListener("storage", look);
      document.removeEventListener("visibilitychange", look);
    };
  }, [giveUpIfSomeoneElses]);

  // Before anything on the page can be pressed: a refusal that nobody hears
  // brings no sign-in page.
  useLayoutEffect(() => {
    let leaving = false;
    onUnauthorized((source) => {
      if (leaving) {
        return;
      }
      // A proxy that refused the API gets one trip to sign the browser in,
      // the first refusal's: the ones arriving with it are the same expiry.
      // A page back from a trip that is still refused, or one holding an
      // unsaved edit, asks first instead.
      if (source === "proxy" && !signInAlreadyTried() && !isAppReloadHeld()) {
        leaving = true;
        startProxySignIn();
        return;
      }
      if (!refused.current) {
        refused.current = true;
        const edit = heldEdit();
        const person = edit?.person ?? lastSignedInAs();
        setKept(edit && person !== null ? { ...edit, person } : null);
      }
      // Hatchdoor's own refusal wins over a proxy's: it is the one the
      // reader can answer here.
      setAuthRefusal((current) => (current === "hatchdoor" ? current : source));
    });
    return () => onUnauthorized(null);
  }, []);

  return (
    <HelpProvider
      demoMode={collection.demoMode}
      signedOut={authRequired}
      onOpenSetupChecklist={
        authRequired ||
        collection.loading ||
        collection.demoMode ||
        amAdmin === false
          ? undefined
          : () => {
              reopenFirstRun();
              navigate("/");
            }
      }
    >
      {authRefusal === "proxy" ? (
        <SignInPrompt
          onTrySignIn={startProxySignIn}
          onSignIn={() => setAuthRefusal("hatchdoor")}
        />
      ) : null}
      {authRefusal === "hatchdoor" ? (
        <SignedOutPage
          kept={kept}
          onSignedIn={(person) => {
            // By id where it is known: a name can change hands (#1062).
            const isBack =
              appPerson() === null
                ? person.sign_in_name === kept?.person
                : kept !== null && !isSomeoneElseSignedIn();
            if (!isBack) {
              onStartOver();
              return;
            }
            claimApp();
            refused.current = false;
            setKept(null);
            setAuthRefusal(null);
            noteSignedInAgain();
            void refreshVaultCollection();
          }}
          onSomeoneElse={() => setKept(null)}
        />
      ) : null}
      {authRefusal === "hatchdoor" && !kept ? null : (
        <div
          className={`app-under-sign-in ${authRefusal === "hatchdoor" ? "is-hidden" : ""}`.trim()}
          inert={authRequired}
        >
          <StartupGate
            status={startup.status}
            connectionIssue={startup.connectionIssue}
            hasSteppedPastGate={startup.hasSteppedPastGate}
            discoveryLoading={collection.loading}
            hasRegistryRecovery={hasRegistryRecovery}
            hasNoVaults={hasNoVaults}
            demoMode={collection.demoMode}
            isAdmin={amAdmin !== false}
            actionError={startup.actionError}
            onAcceptGemma={() => void startup.acceptGemma()}
            onDeclineGemma={() => void startup.declineGemma()}
          >
            <VaultWorkspace
              startupStatus={startup.status}
              modelSetupError={startup.actionError}
              onRetryModelSetup={() => void startup.retryModelSetup()}
            />
            {/* What happened to how this person signs in (#1036), then what is
            new after an upgrade (#418), over the workspace only: the gate holds
            its children until discovery has said whether this is a demo,
            which never shows either (the server refuses them there too). */}
            {!authRequired && !collection.demoMode ? (
              <SinceLastVisit>
                <WhatsNew />
              </SinceLastVisit>
            ) : null}
          </StartupGate>
        </div>
      )}
    </HelpProvider>
  );
}

/** An address that matches no route (#339). The shell around it still works,
 * and the action takes the reader back to the landing route. */
function NotFoundState({ onGoHome }: { onGoHome: () => void }) {
  return (
    <StateBlock
      title="Page Not Found"
      description="Nothing lives at this address. The link may be out of date."
      actionLabel="Go to notes"
      onAction={onGoHome}
    />
  );
}

/** The zero-Vault workspace (#150): a genuine "nothing added yet" instance,
 * indistinguishable whether it is a brand-new install or one just emptied
 * out — driven purely by `vaults.length === 0`, never a first-visit flag.
 * The action opens the same creation flow #148 wires into the Settings
 * index (#153) — this route has no room for the flow itself, so it
 * navigates there and asks it to open immediately. Absent rather than
 * disabled in demo mode, matching every other operator affordance. */
function ZeroVaultState({
  demoMode,
  isAdmin,
  hasPaused,
  managesOthers,
  onAddVault,
}: {
  demoMode: boolean;
  /** Whether the reader has a Vault that is not turned on. */
  hasPaused: boolean;
  /** Whether there are Vaults the reader manages and cannot read. */
  managesOthers: boolean;
  /** Whether the reader can connect a folder. */
  isAdmin: boolean;
  onAddVault: () => void;
}) {
  if (!demoMode && !isAdmin) {
    return (
      <StateBlock
        title="No Vaults Yet"
        description={
          hasPaused
            ? "The Vaults you can open are paused. Settings shows which ones, and whose they are."
            : "No Vault is shared with you yet. Add one of your own, or ask whoever added you to this server to share one."
        }
        actionLabel="Add a Vault"
        onAction={onAddVault}
      />
    );
  }
  return (
    <StateBlock
      title="No Vaults Yet"
      description={
        demoMode
          ? "There are no Vaults here right now."
          : managesOthers
            ? "None of the Vaults on this server is shared with you. Settings lists them, and lets you give yourself access."
            : "Add a Vault to start browsing and searching your notes."
      }
      actionLabel={demoMode ? undefined : "Add a Vault"}
      onAction={demoMode ? undefined : onAddVault}
      help={
        demoMode ? undefined : (
          <ContextualHelpLink to={CONTEXTUAL_HELP.noVaults} />
        )
      }
    />
  );
}

/** A broken start (#150): the registry file itself is unreadable. It opens
 * the ordinary workspace with this documented error block rather than a
 * full-screen gate, as a failed discovery does with its own
 * (`VaultsUnavailableState`). */
function BrokenStartState({
  title = "Vault Registry Unavailable",
  message,
  onTryAgain,
  manual = CONTEXTUAL_HELP.registryRecovery,
}: {
  title?: string;
  message: string;
  onTryAgain?: () => void;
  /** The manual page that explains this start (#423). */
  manual?: ContextualHelp;
}) {
  return (
    <StateBlock
      tone="error"
      title={title}
      description={`${message} Nothing was changed, and your Markdown is untouched.`}
      actionLabel={onTryAgain ? "Try again" : undefined}
      onAction={onTryAgain}
      help={<ContextualHelpLink to={manual} />}
    />
  );
}

/** Discovery failed (#333). The server is usually what is down, and Help
 * fetches the manual from it, so the block explains itself in place and keeps
 * the Help link for when the server is back (#583). */
function VaultsUnavailableState({
  message,
  onTryAgain,
}: {
  message: string;
  onTryAgain: () => void;
}) {
  const said = message.trim();
  return (
    <StateBlock
      tone="error"
      title="Vaults Unavailable"
      description={/[.!?…]$/.test(said) ? said : `${said}.`}
      details={
        <>
          <p className="state-block-label">What this means</p>
          <p>
            The browser could not reach Hatchdoor. The server is offline or
            restarting, or a proxy in front of it answered with an error. Your
            Vaults and notes are untouched.
          </p>
          <p className="state-block-label">What to try</p>
          <ol className="state-block-steps">
            <li>
              Check that Hatchdoor is running and reachable from this device.
            </li>
            <li>Press Try again.</li>
            <li>
              Or wait: the app reloads the list by itself when the connection
              comes back.
            </li>
          </ol>
        </>
      }
      actionLabel="Try again"
      onAction={onTryAgain}
      help={<ContextualHelpLink to={CONTEXTUAL_HELP.vaultsUnavailable} />}
    />
  );
}

export default App;
