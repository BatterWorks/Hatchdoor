/**
 * Settings — the structure settled by the Variant B prototype (issue #58):
 * an index of sections on the left, one section at a time on the right, and
 * the save action belonging to the section rather than the page. A locked
 * setting is not a disabled control: it leaves the form entirely and becomes a
 * record in the "Managed outside this page" plaque below it.
 */

import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useLocation, useNavigate, useSearchParams } from "react-router-dom";

import { LeaveGuard, type LeaveSaveAnswer } from "../../app/LeaveGuard";

import { asReadFailure, readJson, type ReadFailure } from "../../api/apiError";
import { HiddenInDemo } from "../../components/HiddenInDemo";
import { StateBlock } from "../../components/ui";
import { useRunningSave } from "../../hooks/useRunningSave";
import {
  CONTEXTUAL_HELP,
  ContextualHelpLink,
  type ContextualHelp,
} from "../help";
import type {
  ExternalSearchModel,
  LastAgentConnection,
  VaultSummary,
} from "../../types";
import { isHiddenInDemo, type OnADemo } from "../../lib/visiting";
import { isDemoRefusal, sayNothingChanges } from "../../lib/nothingChanges";
import {
  discardHeldDraft,
  listHeldDrafts,
  onDraftHeld,
  type HeldDraft,
} from "../../lib/writeDrafts";
import { refreshVaultCollection, useVaultCollection } from "../../vaults";
import { AgentSwitch, EveryonesKeys } from "../agent-keys";
import { PeopleAndGroups, usePeople } from "../people";
import { SecurityDot, SecurityPage, useSecurityNews } from "../security";
import { loadOwnPage, say, useOwnPageAsRead, YourSignIn } from "../signing-in";
import {
  AccessTable,
  isOwn,
  RemovedVaults,
  useRemovedVaults,
  type Card,
} from "../vault-access";
import { formatWhen } from "./relativeTime";
import { patchSettings, switchAgents } from "./settingsApi";
import { KeptNotice } from "./SettingsPart";
import { SettingsModal } from "./SettingsModal";
import { isUnderIndex } from "./underIndex";
import { useNoteUnsavedSettings } from "./unsavedSettings";
import { UnsavedDrafts, type RestoreCreateDraft } from "./UnsavedDrafts";
import { VaultSettingsDetail, VaultSettingsIndex } from "./VaultSettingsIndex";

const NO_CARD: Card = { show: () => {}, close: () => {} };

type SettingKind = "switch" | "number" | "text" | "secret" | "mode" | "choice";
type Setting = OnADemo & {
  key: string;
  value?: string | null;
  configured?: boolean;
  source: "environment" | "stored" | "default";
  locked: "environment" | "never" | "demo" | null;
  class: "instant" | "reindex";
  kind: SettingKind;
};

/** The opt-in usage report, from the settings response (ADR-45). `report` is
 * the exact report the next send would carry, already indented by the server
 * so the page shows it as text and never rebuilds it. `install_id` is `null`
 * while the report is off. */
type UsageReportStatus = {
  enabled: boolean;
  install_id: string | null;
  report: string;
  /** When the collector last accepted a report, while the report is on. */
  last_sent_at: string | null;
};

type Consequence = "reindex";
type PendingSave = {
  updates: Record<string, string>;
  /** Every consequence already accepted for this same save, so accepting a
   * second one (e.g. a downgrade onto a vault that also needs fresh local
   * history) does not forget the first (issue #57). */
  confirm: Consequence[];
  /** Whether a refusal may open the section it is about: it may for "Save and
   * leave", whose settings can belong to a section off screen (#881). */
  opensSection: boolean;
};
type Confirmation = PendingSave & { consequence: Consequence };

/** What came of a save. A refusal lists the settings the server named, if it
 * named any. */
type SaveOutcome =
  | { state: "saved" }
  | { state: "needs-confirmation"; confirmation: Confirmation }
  | { state: "refused"; keys: string[] };

/** These legacy instance settings describe one Vault. Their controls move to
 * that Vault's page; #149 supplies the detailed Git behaviour and sign-in UI.
 * The two author keys are not among them: they are the server-wide commit
 * identity a Vault without its own falls back to, so they are always shown,
 * whatever the retired `HATCHDOOR_GIT_SYNC_ENABLED` reads (#340). */
const PER_VAULT_SETTING_KEYS = new Set([
  "HATCHDOOR_ARCHIVE_PREFIX",
  "HATCHDOOR_EXCLUDE",
  "HATCHDOOR_GIT_SYNC_ENABLED",
  "HATCHDOOR_GIT_HTTPS_USERNAME",
  "HATCHDOOR_GIT_HTTPS_TOKEN",
  "HATCHDOOR_GIT_DEBOUNCE_SECONDS",
  "HATCHDOOR_GIT_BRANCH",
]);

/** Section order mirrors .env.example (#59), so one vocabulary spans both.
 * "People and groups" is 01 and "Security" 02, and neither is a list of
 * settings. */
const SECTIONS = [
  {
    id: "notes",
    number: "03",
    title: "Notes handling",
    blurb:
      "How this server indexes notes, and who its recorded changes are signed by.",
    manual: CONTEXTUAL_HELP.notesSettings,
  },
  {
    id: "layout",
    number: "04",
    title: "Layout",
    blurb:
      "Which lists sit above the Vault tree and how wide notes run, for everyone who uses this server.",
    manual: CONTEXTUAL_HELP.notesSettings,
  },
  {
    id: "agents",
    number: "05",
    title: "Agent access (MCP)",
    blurb:
      "Whether AI assistants can reach this server, and what they may do at most.",
    manual: CONTEXTUAL_HELP.agentSettings,
  },
  {
    id: "uploads",
    number: "06",
    title: "Uploads",
    blurb: "How large a file may be attached to a note.",
    manual: CONTEXTUAL_HELP.uploadSettings,
  },
  {
    id: "updates",
    number: "07",
    title: "Updates",
    blurb: "Whether Hatchdoor tells you when a newer version is out.",
    manual: CONTEXTUAL_HELP.upgrade,
  },
  {
    id: "usage",
    number: "08",
    title: "Usage report",
    blurb:
      "Whether this server tells Hatchdoor's maintainer how it is set up. This is telemetry, and it is off unless you turn it on.",
    manual: CONTEXTUAL_HELP.usageReport,
  },
] as const;

type SectionId = (typeof SECTIONS)[number]["id"];

/** The two switches over every agent key. Each counts as soon as its question
 * is answered, with a proof, so neither waits for Save. */
const AGENT_SWITCHES = {
  HATCHDOOR_MCP_ENABLED: "connect",
  HATCHDOOR_MCP_WRITE_ENABLED: "change_notes",
} as const;
type AgentSwitchKey = keyof typeof AGENT_SWITCHES;
const isAgentSwitch = (key: string): key is AgentSwitchKey =>
  key in AGENT_SWITCHES;

const COPY: Record<
  string,
  {
    section: SectionId;
    label: string;
    help: string;
    unit?: string;
    /** Shown in the empty box, so the shape of a valid answer is visible. */
    example?: string;
    /** A quiet line under the help, for a fact the help sentence cannot hold. */
    note?: string;
    /** The manual page that explains this setting on its own (#423). */
    manual?: ContextualHelp;
    /** A `choice` setting's options, in order, by the value the server
     * stores (#698). */
    choices?: { value: string; label: string }[];
  }
> = {
  HATCHDOOR_ARCHIVE_PREFIX: {
    section: "notes",
    label: "Archive folder",
    help: "Notes under this folder are treated as archived: still searchable, but ranked below everything else.",
  },
  HATCHDOOR_EXCLUDE: {
    section: "notes",
    label: "Ignore these files and folders",
    help: "Anything matching these patterns is left out of search entirely. Same syntax as a .gitignore file, separated by commas. End a pattern with / to ignore a whole folder and everything in it.",
    example: "drafts/, *.excalidraw.md, 99-scratch/",
    note: "Ignored before your list is read: .obsidian/, .trash/, .hatchdoor-trash/, .DS_Store, *.tmp, *.sync-conflict-*. Start a pattern with ! to bring one of those back.",
  },
  HATCHDOOR_EMBED_LAYERS: {
    section: "notes",
    label: "Meaning search in demoted layers",
    help: "Folders marked with a .hatchdoor-layer file stay out of normal search but still show in the sidebar; assistants can ask for them by name. On, those notes can also be found by meaning. Off, only by exact words, which saves disk space and indexing time.",
  },
  HATCHDOOR_SIDEBAR_CHANGED_ON_DISK: {
    section: "layout",
    label: "Show Changed on disk",
    help: "The notes most recently changed on disk, listed above the Vault tree and on Home. Off removes the list for everyone. Hatchdoor keeps noticing changes, so turning it back on shows them all.",
  },
  HATCHDOOR_SIDEBAR_RECENTLY_VIEWED: {
    section: "layout",
    label: "Show Recently viewed",
    help: "The notes last opened in each browser, listed above the Vault tree and on Home. Off removes the list for everyone. Each browser keeps its list, so turning it back on shows it as it was.",
  },
  HATCHDOOR_NOTE_WIDTH: {
    section: "layout",
    label: "Note width",
    help: "How wide a note's text may run in the Reading view and the editor, for everyone who uses this server. Default keeps lines at a comfortable reading length. Wide allows about a quarter more. Full uses the whole pane. On a screen narrower than the limit, all three look the same.",
    choices: [
      { value: "default", label: "Default" },
      { value: "wide", label: "Wide" },
      { value: "full", label: "Full" },
    ],
  },
  HATCHDOOR_MCP_ENABLED: {
    section: "agents",
    label: "Let assistants connect (MCP)",
    help: "Off means no agent key works, whoever made it.",
  },
  HATCHDOOR_MCP_WRITE_ENABLED: {
    section: "agents",
    label: "Let assistants change notes",
    help: "The most any key may do. Off means every key only reads.",
    manual: CONTEXTUAL_HELP.agentWrites,
  },
  HATCHDOOR_MCP_RATE_LIMITS_ENABLED: {
    section: "agents",
    label: "Limit how fast assistants work",
    help: "At most 120 tool calls per minute for each key, and for all keys together eight running at once, two of them expensive searches. Over the limit, a request is told to retry shortly. Off removes the limits.",
  },
  HATCHDOOR_MCP_ALLOWED_ORIGINS: {
    section: "agents",
    label: "Websites allowed to connect",
    help: "Assistants running inside a browser must come from one of these addresses. Separated by commas.",
  },
  HATCHDOOR_PUBLIC_URL: {
    section: "agents",
    label: "Public address",
    help: "The address people and assistants use to reach this server. Assistants download and upload files through short-lived links built on it, and an invite link starts with it. Left empty, an invite link starts with the address in your browser, and the other links use the address the assistant connected to, as reported by a proxy's forwarded headers (Forwarded, or X-Forwarded-Proto and X-Forwarded-Host). Set it when the proxy sends none of those or serves Hatchdoor under a path; when set, it always wins.",
    example: "https://notes.example.com",
  },
  HATCHDOOR_MAX_ATTACHMENT_BYTES: {
    section: "uploads",
    label: "Largest file from this app",
    help: "The biggest file you can drop into a note from your browser, or an assistant can upload through a link.",
    unit: "in megabytes",
  },
  HATCHDOOR_MCP_MAX_BASE64_BYTES: {
    section: "uploads",
    label: "Largest file from an assistant",
    help: "The biggest file an assistant can send inline, and the biggest it can download. An assistant uploading through a link is held to the limit above instead.",
    unit: "in megabytes",
  },
  HATCHDOOR_UPDATE_CHECK_ENABLED: {
    section: "updates",
    label: "Tell me about new releases",
    help: "Once a day, Hatchdoor sends one request to GitHub's public list of Hatchdoor releases, carrying this server's IP address and the user-agent Hatchdoor, nothing else.",
    manual: CONTEXTUAL_HELP.updateCheck,
  },
  HATCHDOOR_USAGE_REPORT_ENABLED: {
    section: "usage",
    label: "Send a usage report",
    help: "Once a day, Hatchdoor sends the report shown below to telemetry-hatchdoor.battercloud.cc, which Hatchdoor's maintainer runs, to decide which platforms to test and which parts of Hatchdoor people rely on.",
  },
  HATCHDOOR_GIT_SYNC_ENABLED: {
    section: "notes",
    label: "Keep a history of changes",
    help: "Off keeps no history. This machine records every change locally. Send elsewhere also pushes it to a server you already set up.",
  },
  HATCHDOOR_GIT_HTTPS_USERNAME: {
    section: "notes",
    label: "Username",
    help: "The username that goes with the access token below.",
  },
  HATCHDOOR_GIT_HTTPS_TOKEN: {
    section: "notes",
    label: "Access token",
    help: "The token that lets Hatchdoor send changes to the server. Required when sending elsewhere.",
  },
  HATCHDOOR_GIT_DEBOUNCE_SECONDS: {
    section: "notes",
    label: "Wait before recording",
    help: "How long Hatchdoor waits after you stop typing before recording a batch of changes.",
    unit: "in seconds",
  },
  HATCHDOOR_GIT_AUTHOR_NAME: {
    section: "notes",
    label: "Recorded as (name)",
    help: "The name attached to changes recorded in a Vault that has no commit identity of its own.",
  },
  HATCHDOOR_GIT_AUTHOR_EMAIL: {
    section: "notes",
    label: "Recorded as (email)",
    help: "The email attached to changes recorded in a Vault that has no commit identity of its own.",
  },
  HATCHDOOR_GIT_BRANCH: {
    section: "notes",
    label: "Branch",
    help: "Which line of history changes are recorded on. Hatchdoor always uses whichever one your vault folder is already on.",
  },
};

const REINDEX_CONFIRMATION =
  "Saving this rebuilds the search index. The setting takes effect right away and search keeps working the whole time — it just keeps answering from the old setting until the rebuild finishes.";

/** The page's own words for each consequence a save may need consent for
 * (issue #55, #58): the server sends only the machine-readable identifier. */
const CONSEQUENCE_COPY: Record<Consequence, string> = {
  reindex: REINDEX_CONFIRMATION,
};

const BUSY_MESSAGE =
  "Still finishing the last batch of changes. Try again in a few seconds — nothing was lost.";

/** Each lock reason renders the same way and says something different (#47, #56, #55). */
const LOCK_WHY: Record<NonNullable<Setting["locked"]>, string> = {
  environment:
    "This value comes from your .env file, which always wins. To change it, edit that file and restart Hatchdoor.",
  never:
    "Hatchdoor always follows whichever branch your vault folder is on, so there is nothing to choose.",
  demo: "This is fixed for the public demo deployment and cannot be changed from here.",
};

function toMb(bytes: string | null): string {
  if (!bytes) return "";
  const value = Number(bytes);
  if (!Number.isFinite(value)) return bytes;
  return String(Math.round((value / (1024 * 1024)) * 10) / 10);
}

function fromMb(mb: string): string {
  const value = Number(mb);
  if (!Number.isFinite(value)) return mb;
  return String(Math.round(value * 1024 * 1024));
}

/**
 * A locked setting is a record of the same thing the control would have shown,
 * so it is spelled in the same words: On rather than true, a megabyte count
 * rather than a byte count.
 */
function plaqueValue(setting: Setting): string {
  const value = setting.value ?? "";
  if (setting.kind === "switch") return value === "true" ? "On" : "Off";
  if (setting.kind === "choice") {
    return (
      COPY[setting.key]?.choices?.find((choice) => choice.value === value)
        ?.label ?? value
    );
  }
  if (setting.key.includes("BYTES")) return `${toMb(value)} MB`;
  return value || "empty";
}

export function SettingsPage({
  vaults = [],
  onRestoreCreateDraft,
  card = NO_CARD,
}: {
  /** Enabled Vaults, for the held-draft destination picker (#151). */
  vaults?: VaultSummary[];
  /** Held drafts that need a new note stay unrecoverable without it. */
  onRestoreCreateDraft?: RestoreCreateDraft;
  /** The corner card of the app, for what a press in the table did. */
  card?: Card;
} = {}) {
  const location = useLocation();
  const navigate = useNavigate();
  // Set once by the zero-Vault workspace state's `Add a Vault` button
  // (#150) navigating here; consumed on this first render only so a later
  // back/forward visit to `/settings` does not reopen the flow on its own.
  const [autoOpenCreation] = useState(() =>
    Boolean(
      (location.state as { openVaultCreation?: boolean } | null)
        ?.openVaultCreation,
    ),
  );
  /** What leaving a Vault says on the page of the next one, or adding one on
   * its own. */
  const left = (location.state as { left?: string } | null)?.left ?? null;
  useEffect(() => {
    if (autoOpenCreation) {
      navigate(location.pathname + location.search, {
        replace: true,
        state: null,
      });
    }
    // Only ever runs once, right after the initial render consumed the
    // navigation state above — location/navigate are stable across
    // re-renders for this purpose.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const [settings, setSettings] = useState<Setting[]>([]);
  // Why the settings did not load. While it is set `settings` is empty for
  // want of an answer, so nothing here may count it or read it as "all set in
  // .env" (#845).
  const [loadFailure, setLoadFailure] = useState<ReadFailure | null>(null);
  const [lastAgent, setLastAgent] = useState<LastAgentConnection | null>(null);
  const [usageReport, setUsageReport] = useState<UsageReportStatus | null>(
    null,
  );
  const [externalSearchModel, setExternalSearchModel] =
    useState<ExternalSearchModel | null>(null);
  const [heldDrafts, setHeldDrafts] = useState<HeldDraft[]>(() =>
    listHeldDrafts(),
  );
  // The note page this one was opened from can hold a draft as it goes away,
  // or a moment later (#974).
  useEffect(() => {
    const refresh = () => setHeldDrafts(listHeldDrafts());
    refresh();
    return onDraftHeld(refresh);
  }, []);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [banner, setBanner] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  /** The agent switch that waits for its answer, and which way it turns. */
  const [switching, setSwitching] = useState<{
    key: AgentSwitchKey;
    on: boolean;
  } | null>(null);
  const { said } = useOwnPageAsRead();
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    if (left !== null && !loading) {
      // Once: neither a reload nor Back says it again. The page that
      // says it is there once the settings are.
      navigate(location.pathname + location.search, {
        replace: true,
        state: null,
      });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [left, loading]);
  /** The server keeps its settings to admins, and said so. */
  const [isRefused, setIsRefused] = useState(false);
  const [runningSave, trackSave] = useRunningSave();
  const saving = runningSave !== null;
  // The open page is in the address (`?page=layout`, `?vault=<id>`), so Back
  // steps through the pages opened, a reload stays put and a page can be
  // linked (#844, chosen 2026-12-23). It was component state on one address:
  // Back left Settings altogether. A query, not a longer path, because the
  // server answers `/settings` alone as a page it knows.
  const [searchParams, setSearchParams] = useSearchParams();
  const pageParam = searchParams.get("page");
  const active: SectionId =
    SECTIONS.find((item) => item.id === pageParam)?.id ?? "notes";
  const { allVaults } = useVaultCollection();
  const { people } = usePeople();
  const hasNews = useSecurityNews();
  // Somebody can become an admin, or stop being one, while this is open.
  const isKnownAdmin = people?.find((person) => person.you)?.admin;
  const isAdmin = isKnownAdmin ?? !isRefused;
  const { removed, reload: reloadRemoved } = useRemovedVaults(
    isKnownAdmin === true,
  );
  const addressedVaultId = searchParams.get("vault");
  // Someone who is no admin has no section, so theirs opens on their first
  // Vault, and on their sign-in while they have none.
  const firstVaultId =
    isAdmin || pageParam
      ? undefined
      : (allVaults.find(isOwn) ?? allVaults[0])?.vault_id;
  /** The Vault being left, for as long as the reader stays at the address
   * they left it from. */
  const [leaving, setLeaving] = useState<{
    vaultId: string;
    from: string;
  } | null>(null);
  const leavingVaultId =
    leaving?.from === location.key ? leaving.vaultId : undefined;
  const selectedVaultId =
    addressedVaultId ?? leavingVaultId ?? firstVaultId ?? null;
  const showPeople = !selectedVaultId && pageParam === "people";
  // The table of who can open what, which takes the whole width.
  const showAccess = !selectedVaultId && pageParam === "access";
  const showSecurity = !selectedVaultId && pageParam === "security" && isAdmin;
  const showRemoved =
    !selectedVaultId && pageParam === "removed" && removed !== null;
  const showDrafts =
    !selectedVaultId && pageParam === "drafts" && heldDrafts.length > 0;
  const showYou =
    !selectedVaultId &&
    !showPeople &&
    !showSecurity &&
    !showAccess &&
    !showRemoved &&
    !showDrafts &&
    (pageParam === "you" || !isAdmin);
  /** Whether the page is a section of settings. */
  const showSection =
    !selectedVaultId &&
    !showYou &&
    !showPeople &&
    !showSecurity &&
    !showAccess &&
    !showRemoved &&
    !showDrafts;
  // On a narrow page the index stacks above the page it opens, so choosing a
  // row changed nothing on screen (#844): bring the opened page into view.
  const indexRef = useRef<HTMLElement>(null);
  const revealOpenedPage = () => {
    if (!isUnderIndex(indexRef.current?.nextElementSibling)) {
      return;
    }
    const reveal = () =>
      indexRef.current?.nextElementSibling?.scrollIntoView?.({
        block: "start",
      });
    requestAnimationFrame(reveal);
    // And once more when the page has its height: a Vault's page arrives
    // after a read, and the first scroll stopped where the short page ended,
    // with the heading at the foot of the screen.
    window.setTimeout(reveal, 350);
  };

  // A page opened by its address (a link from the sidebar, a reload, Back)
  // gets the same treatment as one opened by a tap on its row: on a phone
  // it used to sit below the fold, under the whole index. Plain `/settings`
  // names no page and stays at the top, unless the settings did not load: the
  // reason stands where the page would (#845).
  const openedByAddress = addressedVaultId ?? pageParam;
  useEffect(() => {
    if ((openedByAddress || loadFailure) && !loading) revealOpenedPage();
    // `revealOpenedPage` reads refs and the drawn boxes only.
  }, [openedByAddress, loadFailure, loading]);

  const handleDiscardHeldDraft = (id: string) => {
    discardHeldDraft(id);
    const next = listHeldDrafts();
    setHeldDrafts(next);
    // Recovery is a migration artefact, not a standing feature: once the
    // last held draft is dealt with, the section withdraws for good.
    if (next.length === 0) {
      setSearchParams({}, { replace: true });
    }
  };

  const load = async () => {
    const payload = await readJson<{
      settings: Setting[];
      last_agent?: LastAgentConnection | null;
      usage_report?: UsageReportStatus;
      external_search_model?: ExternalSearchModel;
    }>("/api/settings", "Settings could not be loaded");
    setSettings(payload.settings);
    setLastAgent(payload.last_agent ?? null);
    setExternalSearchModel(payload.external_search_model ?? null);
    setUsageReport(payload.usage_report ?? null);
    setDrafts({});
    setErrors({});
  };

  const loadPage = () =>
    load()
      .then(() => {
        setLoadFailure(null);
        setIsRefused(false);
      })
      .catch((error: unknown) => {
        const failure = asReadFailure(error, "Settings could not be loaded.");
        const refused = failure.code === "not_an_admin";
        setIsRefused(refused);
        setLoadFailure(refused ? null : failure);
      })
      .finally(() => setLoading(false));

  useEffect(() => {
    if (isAdmin) void loadPage();
    // Once, on opening the page, and again for a new admin; Try again asks
    // again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isAdmin]);

  const loadFailureSentence = loadFailure?.serverAway
    ? "These settings could not be loaded because the server can't be reached."
    : "Settings could not be loaded.";

  // The Vault list beside the settings goes missing with them, and says
  // nothing of its own while the server is away.
  const tryAgain = () => {
    // The loading screen replaces the whole page, a Vault's fields with it, so
    // an open Vault stays on screen while the settings are read (#854).
    if (!selectedVaultId) setLoading(true);
    if (loadFailure?.serverAway) void refreshVaultCollection();
    void loadPage();
  };

  const section = useMemo(
    () => SECTIONS.find((item) => item.id === active)!,
    [active],
  );

  const effective = (setting: Setting) =>
    drafts[setting.key] ?? setting.value ?? "";

  const visible = (setting: Setting) =>
    Boolean(COPY[setting.key]) && !PER_VAULT_SETTING_KEYS.has(setting.key);
  const inSection = (id: SectionId) =>
    settings.filter((item) => COPY[item.key]?.section === id && visible(item));

  const fields = inSection(active);
  const editable = fields.filter((item) => !item.locked);
  const locked = fields.filter((item) => item.locked);
  const dirtyKeys = editable
    .filter((item) => drafts[item.key] !== undefined)
    .map((item) => item.key);

  // The footer counts with the same test the sections render with, so it
  // cannot claim a row no section shows (#340).
  const editableCount = settings.filter(
    (item) => visible(item) && !item.locked,
  ).length;
  const pinnedCount = settings.filter(
    (item) => visible(item) && item.locked === "environment",
  ).length;

  const edit = (key: string, value: string) => {
    setSaved(null);
    setDrafts((old) => ({ ...old, [key]: value }));
  };

  // Discard and a successful save are scoped to the keys they were about, not
  // the whole page: `drafts` spans every section, and the buttons that act on
  // it name one (#338). Discard drops every key the active section owns, shown
  // or not.
  const withoutKeys = <T,>(record: Record<string, T>, keys: Set<string>) =>
    Object.fromEntries(
      Object.entries(record).filter(([key]) => !keys.has(key)),
    );

  const discard = () => {
    const sectionKeys = new Set(
      Object.keys(drafts).filter((key) => COPY[key]?.section === active),
    );
    setDrafts((old) => withoutKeys(old, sectionKeys));
    setErrors((old) => withoutKeys(old, sectionKeys));
    setBanner(null);
    setBusy(null);
    setSaved(null);
  };

  const sentValue = (key: string, draft: string) =>
    key.includes("BYTES") ? fromMb(draft) : draft;

  const send = async (pending: PendingSave): Promise<SaveOutcome> => {
    const { updates, confirm } = pending;
    setErrors({});
    setBanner(null);
    setBusy(null);
    setSaved(null);
    try {
      const response = await patchSettings(updates, confirm);
      const payload = (await response.json()) as {
        settings?: Setting[];
        last_agent?: LastAgentConnection | null;
        usage_report?: UsageReportStatus;
        code?: string;
        error?: string;
        fields?: { key: string | null; message: string }[];
        confirmation_required?: Consequence;
      };
      if (isDemoRefusal(payload)) {
        sayNothingChanges();
        return { state: "refused", keys: [] };
      }
      if (response.status === 409 && payload.confirmation_required) {
        return {
          state: "needs-confirmation",
          confirmation: {
            ...pending,
            consequence: payload.confirmation_required,
          },
        };
      }
      if (response.status === 409) {
        setBusy(BUSY_MESSAGE);
        return { state: "refused", keys: [] };
      }
      if (!response.ok) {
        const fields = payload.fields ?? [];
        setErrors(
          Object.fromEntries(
            fields
              .filter((field) => field.key)
              .map((field) => [field.key!, field.message]),
          ),
        );
        // A refusal with no key belongs to no single setting (issue #55) —
        // render it as a form-level message near the section actions rather
        // than dropping it.
        const general = fields
          .filter((field) => !field.key)
          .map((field) => field.message);
        setBanner(
          general.length > 0
            ? general.join(" ")
            : (payload.error ?? "Nothing was saved."),
        );
        return {
          state: "refused",
          keys: fields.flatMap((field) => field.key ?? []),
        };
      }
      setSettings(payload.settings ?? settings);
      if (payload.last_agent !== undefined) setLastAgent(payload.last_agent);
      if (payload.usage_report) setUsageReport(payload.usage_report);
      // What was typed meanwhile is not what was sent.
      setDrafts((old) =>
        Object.fromEntries(
          Object.entries(old).filter(
            ([key, draft]) => sentValue(key, draft) !== updates[key],
          ),
        ),
      );
      setSaved("Saved");
      return { state: "saved" };
    } catch {
      setBanner("Settings could not be saved. Try again.");
      return { state: "refused", keys: [] };
    }
  };

  /** What the page does about a save that did not go through: asks for the
   * consent it needs, or opens the section that shows why it was refused. That
   * is the first with a setting the server named or, when it named none, with a
   * setting that was sent. `null` when there is nothing to do, as when the page
   * on screen shows the reason already. A Vault's page and the unsaved drafts
   * never do (#881). */
  const answerTo = (
    outcome: SaveOutcome,
    { updates, opensSection }: PendingSave,
  ): (() => void) | null => {
    if (outcome.state === "saved") return null;
    if (outcome.state === "needs-confirmation")
      return () => setConfirmation(outcome.confirmation);
    if (!opensSection) return null;
    const { keys } = outcome;
    const concerns = (id: SectionId, among: string[]) =>
      among.some((key) => COPY[key]?.section === id);
    if (showSection && (keys.length === 0 || concerns(active, keys)))
      return null;
    const among = keys.length > 0 ? keys : Object.keys(updates);
    const target = SECTIONS.find((item) => concerns(item.id, among));
    return target ? () => setSearchParams({ page: target.id }) : null;
  };

  // The history entry on screen, for a save answered after the reader moved on.
  const entryRef = useRef<string | null>(null);
  useEffect(() => {
    entryRef.current = location.key;
    return () => {
      entryRef.current = null;
    };
  }, [location.key]);

  // `answerTo` as the page stands now, for a refusal that comes in later.
  const latestAnswerTo = useRef(answerTo);
  useEffect(() => {
    latestAnswerTo.current = answerTo;
  });

  /** What a move out of Settings, made while a save runs, hears of it: when the
   * save did not go through, the reader stays and gets to see why. */
  const answerToMove = (outcome: SaveOutcome, pending: PendingSave) =>
    outcome.state === "saved" ||
    (() =>
      latestAnswerTo.current(outcome, { ...pending, opensSection: true })?.());

  /** A save the page sends itself. */
  const sendFromPage = (pending: PendingSave) => {
    const run = async (): Promise<LeaveSaveAnswer> => {
      const outcome = await send(pending);
      const asks = outcome.state === "needs-confirmation";
      if (asks || entryRef.current === location.key)
        answerTo(outcome, pending)?.();
      return asks ? false : answerToMove(outcome, pending);
    };
    void trackSave(run());
  };

  const save = () => {
    const updates = Object.fromEntries(
      editable
        .filter((item) => drafts[item.key] !== undefined)
        .map((item) => [item.key, sentValue(item.key, drafts[item.key])]),
    );
    if (Object.keys(updates).length === 0) return;
    const rebuilds = editable.some(
      (item) => drafts[item.key] !== undefined && item.class === "reindex",
    );
    if (rebuilds) {
      // The page's own reindex confirmation, shown before ever contacting the
      // server: nicer UX, but the server remains the authority (issue #57) —
      // the save still carries "reindex" in `confirm`, and an API caller that
      // skips this dialog still gets refused with `409` by the server.
      setConfirmation({
        consequence: "reindex",
        updates,
        confirm: [],
        opensSection: false,
      });
      return;
    }
    sendFromPage({ updates, confirm: [], opensSection: false });
  };

  // Every section's unsaved rows, for the question asked on the way out of
  // Settings: the page's own Save names one section, and leaving drops all.
  const unsavedRows = settings.filter(
    (item) => !item.locked && drafts[item.key] !== undefined,
  );
  useNoteUnsavedSettings(unsavedRows.length > 0);
  const saveEverything = async (
    opensSection: boolean,
  ): Promise<LeaveSaveAnswer> => {
    const updates = Object.fromEntries(
      unsavedRows.map((item) => [
        item.key,
        sentValue(item.key, drafts[item.key]),
      ]),
    );
    const pending = { updates, confirm: [], opensSection };
    if (unsavedRows.some((item) => item.class === "reindex")) {
      // Stay, and show what this save sets off before anything is sent.
      return () => setConfirmation({ ...pending, consequence: "reindex" });
    }
    const sent = send(pending);
    // Back to a Vault's page meanwhile lets this move go, and the next one has
    // to know of the save.
    void trackSave(sent.then((outcome) => answerToMove(outcome, pending)));
    const outcome = await sent;
    // Back to another section can have changed the page meanwhile.
    return (
      latestAnswerTo.current(outcome, pending) ?? outcome.state === "saved"
    );
  };

  const switchAgentsTo = async (
    key: AgentSwitchKey,
    on: boolean,
    proof?: string,
  ) => {
    const answer = await switchAgents<{ settings: Setting[] }>(key, on, proof);
    if ("saved" in answer) {
      setSettings(answer.saved.settings);
    }
    // It says what keys can do now, and whether a proof still counts.
    await loadOwnPage();
    return "refused" in answer ? answer.refused : null;
  };

  const control = (setting: Setting) => {
    const copy = COPY[setting.key];
    const value = effective(setting);

    if (setting.kind === "switch") {
      const on = value === "true";
      return (
        <button
          type="button"
          className="settings-toggle"
          aria-label={copy.label}
          aria-pressed={on}
          onClick={() => {
            const { key } = setting;
            if (isAgentSwitch(key)) {
              say(null);
              setSwitching({ key, on: !on });
            } else {
              edit(key, on ? "false" : "true");
            }
          }}
        >
          <span className="settings-toggle-track">
            <span className="settings-toggle-knob" />
          </span>
          <span>{on ? "On" : "Off"}</span>
        </button>
      );
    }

    if (setting.kind === "choice") {
      return (
        <div
          className="settings-segmented"
          role="group"
          aria-label={copy.label}
        >
          {(copy.choices ?? []).map((choice) => (
            <button
              key={choice.value}
              type="button"
              aria-pressed={value === choice.value}
              onClick={() => edit(setting.key, choice.value)}
            >
              {choice.label}
            </button>
          ))}
        </div>
      );
    }

    if (setting.kind === "number") {
      // Drafts for a BYTES setting are already in megabytes (what the box
      // shows and what the user types); only the value read straight off the
      // server (in bytes, before any edit) needs converting. Applying toMb
      // to an in-progress MB draft double-converts it down to ~0 (S2).
      const shown =
        setting.key.includes("BYTES") && drafts[setting.key] === undefined
          ? toMb(value)
          : value;
      return (
        <div className="settings-inline">
          <input
            className="settings-input settings-input-short"
            type="number"
            aria-label={copy.label}
            value={shown}
            onChange={(event) => edit(setting.key, event.target.value)}
          />
          {copy.unit ? (
            <span className="settings-unit">{copy.unit}</span>
          ) : null}
        </div>
      );
    }

    return (
      <input
        className="settings-input"
        type="text"
        aria-label={copy.label}
        placeholder={copy.example}
        value={value}
        onChange={(event) => edit(setting.key, event.target.value)}
      />
    );
  };

  if (loading) {
    return (
      <div className="settings-page">
        <p className="settings-muted">Loading settings…</p>
      </div>
    );
  }

  const unsavedMessage =
    unsavedRows.length === 1
      ? "One setting you changed is not saved yet."
      : `${unsavedRows.length} settings you changed are not saved yet.`;

  return (
    <div className="settings-page">
      {/* The router holds one guard at a time, so an open Vault's page has it
          and asks about these too (#854). */}
      {selectedVaultId ? null : (
        <LeaveGuard
          when={unsavedRows.length > 0}
          message={unsavedMessage}
          // Another page of Settings keeps the changes: they wait there.
          keepsWork={(next, current) => next.pathname === current.pathname}
          runningSave={runningSave}
          onSave={() => saveEverything(true)}
        />
      )}
      {showAccess ? (
        <AccessTable
          card={card}
          onBack={() => setSearchParams({ page: "people" })}
          onOpen={(what, id) =>
            setSearchParams(
              what === "vault"
                ? { vault: id, from: "access" }
                : { page: "people", [what]: id, from: "access" },
            )
          }
        />
      ) : (
        <div className="settings-layout">
          <aside className="settings-index" ref={indexRef}>
            <VaultSettingsIndex
              selectedVaultId={selectedVaultId}
              onSelectVault={(vaultId, said) => {
                setSearchParams(
                  { vault: vaultId },
                  // The browser keeps text there, and no more.
                  typeof said === "string"
                    ? { state: { left: said } }
                    : undefined,
                );
                revealOpenedPage();
              }}
              removed={{
                count: removed?.length ?? 0,
                isOpen: showRemoved,
                onOpen: () => {
                  setSearchParams({ page: "removed" });
                  revealOpenedPage();
                },
              }}
              autoOpenCreation={autoOpenCreation}
              serverAwaySaid={loadFailure?.serverAway}
              isAdmin={isAdmin}
            />
            <p className="settings-index-group">You</p>
            <nav aria-label="You">
              <button
                type="button"
                className="settings-index-item"
                data-active={showYou}
                onClick={() => {
                  setSearchParams({ page: "you" });
                  revealOpenedPage();
                }}
              >
                <span className="settings-index-title">
                  Your sign-in and agent keys
                </span>
              </button>
            </nav>
            <p className="settings-index-group">This server</p>
            <nav aria-label="Settings sections">
              <button
                type="button"
                className="settings-index-item"
                data-active={showPeople}
                onClick={() => {
                  setSearchParams({ page: "people" });
                  revealOpenedPage();
                }}
              >
                {isAdmin ? (
                  <span className="settings-index-num">01</span>
                ) : null}
                <span className="settings-index-title">People and groups</span>
                {people ? (
                  <span className="settings-index-count">{people.length}</span>
                ) : null}
              </button>
              {isAdmin ? (
                <button
                  type="button"
                  className="settings-index-item"
                  data-active={showSecurity}
                  aria-label={hasNews ? "Security, something new" : undefined}
                  onClick={() => {
                    setSearchParams({ page: "security" });
                    revealOpenedPage();
                  }}
                >
                  <span className="settings-index-num">02</span>
                  <span className="settings-index-title">Security</span>
                  {hasNews ? <SecurityDot /> : null}
                </button>
              ) : null}
              {heldDrafts.length > 0 ? (
                <button
                  type="button"
                  className="settings-index-item"
                  data-active={showDrafts}
                  onClick={() => {
                    setSearchParams({ page: "drafts" });
                    revealOpenedPage();
                  }}
                >
                  <span className="settings-index-title">Unsaved drafts</span>
                  <span className="settings-index-count">
                    {heldDrafts.length}
                  </span>
                </button>
              ) : null}
              {(isAdmin ? SECTIONS : []).map((item) => {
                const rows = inSection(item.id);
                const dirty = rows.some(
                  (row) => drafts[row.key] !== undefined && !row.locked,
                );
                return (
                  <button
                    key={item.id}
                    type="button"
                    className="settings-index-item"
                    // A Vault's page is open instead while one is selected, and
                    // the row lit up beside it claimed two pages at once.
                    data-active={showSection && item.id === active}
                    onClick={() => {
                      setSearchParams({ page: item.id });
                      revealOpenedPage();
                    }}
                  >
                    <span className="settings-index-num">{item.number}</span>
                    <span className="settings-index-title">{item.title}</span>
                    {dirty ? (
                      <span className="settings-dirty" aria-label="unsaved" />
                    ) : null}
                    {loadFailure ? null : (
                      <span className="settings-index-count">
                        {rows.filter((row) => !row.locked).length}/{rows.length}
                      </span>
                    )}
                  </button>
                );
              })}
            </nav>
            {isAdmin ? (
              <div className="settings-index-foot">
                {loadFailure ? (
                  // A section's page says it in full, where its rows would be. A
                  // Vault's page and the drafts have rows of their own.
                  !showSection ? (
                    <p>
                      {loadFailureSentence}{" "}
                      <button
                        type="button"
                        className="settings-link"
                        onClick={tryAgain}
                      >
                        Try again
                      </button>
                    </p>
                  ) : null
                ) : editableCount === 0 ? (
                  <p>
                    Every setting is set in <code>.env</code>. Nothing on this
                    page can be changed from here.
                  </p>
                ) : (
                  <p>
                    {editableCount} editable here, {pinnedCount} set in{" "}
                    <code>.env</code>.
                  </p>
                )}
              </div>
            ) : null}
          </aside>

          {selectedVaultId ? (
            <VaultSettingsDetail
              // One component per Vault, so nothing typed or announced on one
              // Vault's page carries over to the next (#645).
              key={selectedVaultId}
              vaultId={selectedVaultId}
              serverIdentity={
                loadFailure || !isAdmin
                  ? null
                  : {
                      name:
                        settings.find(
                          (item) => item.key === "HATCHDOOR_GIT_AUTHOR_NAME",
                        )?.value ?? "",
                      email:
                        settings.find(
                          (item) => item.key === "HATCHDOOR_GIT_AUTHOR_EMAIL",
                        )?.value ?? "",
                    }
              }
              otherUnsaved={{
                count: unsavedRows.length,
                message: unsavedMessage,
                runningSave,
                save: saveEverything,
              }}
              arrivedWith={left}
              isAdmin={isKnownAdmin}
              back={
                searchParams.get("from") === "access"
                  ? {
                      label: "Who can open what",
                      onClick: () => setSearchParams({ page: "access" }),
                    }
                  : null
              }
              onDisconnect={() => setSearchParams({}, { replace: true })}
              onLeave={() => {
                // This page can be the one Settings opened on by itself. It
                // has to outlive the Vault, to say how leaving went. Not by a
                // change of address: the Vault can be off the list before the
                // router has drawn one.
                setLeaving({ vaultId: selectedVaultId, from: location.key });
              }}
              onLeft={(name) => {
                const next = allVaults.find(
                  (vault) => vault.vault_id !== selectedVaultId,
                );
                setSearchParams(next ? { vault: next.vault_id } : {}, {
                  replace: true,
                  state: { left: `You left ${name}.` },
                });
              }}
            />
          ) : showYou ? (
            <YourSignIn arrivedWith={left} />
          ) : showPeople ? (
            <PeopleAndGroups />
          ) : showSecurity ? (
            <SecurityPage />
          ) : showRemoved ? (
            <RemovedVaults removed={removed ?? []} reload={reloadRemoved} />
          ) : showDrafts ? (
            <UnsavedDrafts
              drafts={heldDrafts}
              vaults={vaults}
              onRestoreCreateDraft={onRestoreCreateDraft}
              onDiscard={handleDiscardHeldDraft}
            />
          ) : (
            <div className="settings-main">
              {active === "agents" && said ? (
                <KeptNotice said={said} onClose={() => say(null)} />
              ) : null}
              <div className="settings-sec-head">
                <div>
                  <h2 className="settings-sec-title">
                    <span className="settings-sec-num">{section.number}</span>{" "}
                    {section.title}
                  </h2>
                  <p className="settings-sec-blurb">
                    {section.blurb} <ContextualHelpLink to={section.manual} />
                  </p>
                  {active === "agents" && !loadFailure ? (
                    <p className="settings-sec-blurb" data-testid="last-agent">
                      {lastAgent
                        ? `${lastAgent.name} connected ${
                            formatWhen(lastAgent.connected_at) ?? "just now"
                          }`
                        : "No agent has connected yet"}
                    </p>
                  ) : null}
                  {/* Set in .env only (ADR-56), so a line, not a row: there is
                    nothing here to edit, and no line for a built-in model. */}
                  {active === "notes" && externalSearchModel ? (
                    <p
                      className="settings-sec-blurb"
                      data-testid="external-search-model"
                    >
                      Search model: {externalSearchModel.model} at{" "}
                      {externalSearchModel.address ? (
                        <code>{externalSearchModel.address}</code>
                      ) : (
                        <HiddenInDemo />
                      )}
                      , set in <code>.env</code>. {externalSearchModel.note}
                    </p>
                  ) : null}
                </div>
                {/* A section with nothing to edit is a record, not a form: no dead
                save button above a plaque holding all its content. */}
                {editable.length === 0 ? null : (
                  <div className="settings-sec-actions">
                    {saved ? (
                      <span className="settings-ok">{saved}</span>
                    ) : null}
                    <button
                      type="button"
                      className="settings-btn"
                      onClick={discard}
                      disabled={dirtyKeys.length === 0 || saving}
                    >
                      Discard
                    </button>
                    <button
                      type="button"
                      className="settings-btn settings-btn-hot"
                      onClick={save}
                      disabled={dirtyKeys.length === 0 || saving}
                    >
                      {saving ? "Saving…" : "Save"}
                    </button>
                  </div>
                )}
              </div>

              {loadFailure ? (
                <StateBlock
                  tone="error"
                  title="Settings Unavailable"
                  description={loadFailureSentence}
                  actionLabel="Try again"
                  onAction={tryAgain}
                />
              ) : null}
              {banner ? (
                <div
                  className="settings-notice settings-notice-err"
                  role="alert"
                >
                  {banner}
                </div>
              ) : null}
              {busy ? (
                <div
                  className="settings-notice settings-notice-warn"
                  role="alert"
                >
                  {busy}
                </div>
              ) : null}

              {/* A save drops the drafts it sent, so none is typed meanwhile. */}
              <div
                className="settings-rows"
                data-empty={editable.length === 0}
                inert={saving}
              >
                {editable.map((setting, index) => {
                  const copy = COPY[setting.key];
                  const error = errors[setting.key];
                  // The server-wide commit identity is history, not indexing
                  // (#530): a sub-heading sets the two rows apart.
                  const groupLabel =
                    setting.key === "HATCHDOOR_GIT_AUTHOR_NAME" ||
                    (setting.key === "HATCHDOOR_GIT_AUTHOR_EMAIL" &&
                      editable[index - 1]?.key !== "HATCHDOOR_GIT_AUTHOR_NAME")
                      ? "History (Git)"
                      : null;
                  return (
                    <Fragment key={setting.key}>
                      {groupLabel ? (
                        <p className="settings-group-label">{groupLabel}</p>
                      ) : null}
                      <div
                        className={`settings-row${error ? " has-error" : ""}`}
                      >
                        <div>
                          <div className="settings-row-label">
                            {copy.label}
                            {drafts[setting.key] !== undefined ? (
                              <span
                                className="settings-dirty"
                                aria-label="unsaved"
                              />
                            ) : null}
                          </div>
                          <p className="settings-row-help">
                            {copy.help}
                            {copy.manual ? (
                              <>
                                {" "}
                                <ContextualHelpLink to={copy.manual} />
                              </>
                            ) : null}
                          </p>
                          {copy.note ? (
                            <p className="settings-row-note">{copy.note}</p>
                          ) : null}
                          {setting.class === "reindex" ? (
                            <p className="settings-row-class">
                              Saving this rebuilds the search index.
                            </p>
                          ) : null}
                          {error ? (
                            <p className="settings-error">{error}</p>
                          ) : null}
                        </div>
                        <div>
                          {isHiddenInDemo(setting, "value") ? (
                            <HiddenInDemo />
                          ) : (
                            control(setting)
                          )}
                        </div>
                      </div>
                    </Fragment>
                  );
                })}
              </div>

              {locked.length ? (
                <div className="settings-plaque">
                  <p className="settings-plaque-head">
                    Managed outside this page
                  </p>
                  <dl>
                    {locked.map((setting) => {
                      const copy = COPY[setting.key];
                      return (
                        <div className="settings-plaque-row" key={setting.key}>
                          <dt>
                            {copy.label}
                            <code>{setting.key}</code>
                            {copy.manual ? (
                              <ContextualHelpLink to={copy.manual} />
                            ) : null}
                          </dt>
                          <dd>
                            {isHiddenInDemo(setting, "value") ? (
                              <HiddenInDemo />
                            ) : (
                              plaqueValue(setting)
                            )}
                          </dd>
                        </div>
                      );
                    })}
                  </dl>
                  {[...new Set(locked.map((setting) => setting.locked!))].map(
                    (reason) => (
                      <p className="settings-plaque-why" key={reason}>
                        {LOCK_WHY[reason]}
                      </p>
                    ),
                  )}
                </div>
              ) : null}

              {active === "agents" && !loadFailure ? <EveryonesKeys /> : null}

              {/* The server builds this text with the code that builds the real
              report, so it is shown as it arrives and never reformatted. */}
              {active === "usage" && usageReport ? (
                <div className="settings-report" data-testid="usage-report">
                  {usageReport.install_id ? (
                    <p className="settings-report-id">
                      <span>Install ID</span>
                      <code>{usageReport.install_id}</code>
                    </p>
                  ) : null}
                  {usageReport.enabled && usageReport.install_id ? (
                    <p
                      className="settings-report-id"
                      data-testid="usage-report-last-sent"
                    >
                      <span>Last report</span>{" "}
                      {usageReport.last_sent_at ? (
                        <time
                          dateTime={usageReport.last_sent_at}
                          title={usageReport.last_sent_at}
                        >
                          {formatWhen(usageReport.last_sent_at) ??
                            usageReport.last_sent_at}
                        </time>
                      ) : (
                        <span>None sent yet</span>
                      )}
                    </p>
                  ) : null}
                  <p className="settings-plaque-head">
                    {usageReport.enabled && usageReport.install_id
                      ? "The next report"
                      : "The report this server would send"}
                  </p>
                  <pre className="settings-report-body" tabIndex={0}>
                    {usageReport.report}
                  </pre>
                </div>
              ) : null}
            </div>
          )}
        </div>
      )}

      {switching ? (
        <AgentSwitch
          which={AGENT_SWITCHES[switching.key]}
          on={switching.on}
          run={(proof) => switchAgentsTo(switching.key, switching.on, proof)}
          onClose={() => setSwitching(null)}
        />
      ) : null}
      {confirmation ? (
        <SettingsModal
          label="Before this is saved"
          onClose={() => setConfirmation(null)}
        >
          <h3>Before this is saved</h3>
          <p>{CONSEQUENCE_COPY[confirmation.consequence]}</p>
          <div className="settings-modal-actions">
            <button
              type="button"
              className="settings-btn"
              onClick={() => setConfirmation(null)}
            >
              Cancel
            </button>
            <button
              type="button"
              className="settings-btn settings-btn-hot"
              onClick={() => {
                const { consequence, ...pending } = confirmation;
                setConfirmation(null);
                sendFromPage({
                  ...pending,
                  confirm: [...pending.confirm, consequence],
                });
              }}
            >
              Go ahead
            </button>
          </div>
        </SettingsModal>
      ) : null}
    </div>
  );
}
