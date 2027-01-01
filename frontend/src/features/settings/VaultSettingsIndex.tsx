import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { Location } from "react-router-dom";

import { apiFetch } from "../../api/api";
import { LeaveGuard, type LeaveSaveAnswer } from "../../app/LeaveGuard";
import { UnknownCount, VaultSlot } from "../../app/vaultSlot";
import {
  firstDownloadRunning,
  readFailureSentence,
  type VaultSlotState,
} from "../../app/vaultSlotLogic";
import { HiddenInDemo, SwitchedOffInput } from "../../components/HiddenInDemo";
import { StateBlock } from "../../components/ui";
import {
  CONTEXTUAL_HELP,
  ContextualHelpLink,
  gitConsoleHelp,
  vaultConditionHelp,
} from "../help";
import { useRunningSave } from "../../hooks/useRunningSave";
import { copyText } from "../../lib/clipboard";
import { sayRefusal } from "../../lib/nothingChanges";
import { isHiddenInDemo, useIsVisitor } from "../../lib/visiting";
import type { VaultId, VaultSource, VaultSummary } from "../../types";
import { useVaultCollection, useVaultProjection } from "../../vaults";
import { useAmAdmin, useOwnPage } from "../signing-in";
import {
  AccessList,
  CannotLeave,
  CannotRead,
  isOwn,
  LeaveVault,
  manages,
  SharedWith,
  ShareVault,
  whose,
  YourAccess,
  canChange,
  canRead,
  GiveVault,
} from "../vault-access";
import { formatWhen } from "./relativeTime";
import { SettingsModal } from "./SettingsModal";
import { BackLink, type Back } from "./SettingsPart";
import { VaultCreationDialog } from "./VaultCreation";
import {
  behaviorOf,
  behaviorOptions,
  clearRecoveryPending,
  describeGitFailure,
  describeRecoveryFailure,
  fetchRegistryRevision,
  gitSource,
  type GitBehavior,
  type GitFailureDescription,
  isRecoveryPending,
  isRemoteBacked,
  markRecoveryPending,
  MAX_POLL_MINUTES,
  MIN_POLL_MINUTES,
  missingRequiredRepositoryUrl,
  parseExcludePatterns,
  recoverPausedVault,
  recoveryBranchName,
  recoveryBranchUrl,
  type RetiredCheckout,
  retiredCheckoutNote,
  savedMessage,
  REPOSITORY_URL_REQUIRED_MESSAGE,
  requestJson,
  sameSourceIdentity,
  isFolderHidden,
  isFromGit,
  sourceFolder,
  sourceLabel,
} from "./vaultGitBehavior";
import {
  credentialsPatch,
  followVault,
  formFromVault,
  hasUnsavedChanges,
  sourceFromForm,
  type VaultForm,
  withBehavior,
} from "./vaultForm";

function conditionSentence(slot: VaultSlotState): string {
  return slot.kind === "condition"
    ? slot.sentence
    : "This Vault is ready to use.";
}

/** The identity lines that depend on the Git behaviour: fields for one with a
 * remote, text for Local history. `unset` is what an empty one says. */
const PLAQUE_FIELDS = [
  {
    name: "Repository",
    label: "Repository URL",
    field: "repositoryUrl",
    unset: "not set",
  },
  {
    name: "Branch",
    label: "Branch",
    field: "branch",
    unset: "repository default",
  },
  {
    name: "Folder",
    label: "Folder within the repository",
    field: "subdirectory",
    unset: "repository root",
  },
] as const;

/** What the detail header knows about a Vault's last change: still being
 * read, refused (an unavailable or still-indexing Vault answers `/recent`
 * with an error), or read, possibly with nothing in it yet. */
type LastChange =
  | { state: "loading" }
  | { state: "unavailable" }
  | { state: "loaded"; mtimeNs: number | undefined };

function lastChanged(change: LastChange): string {
  if (change.state === "loading") return "checking last change";
  if (change.state === "unavailable") return "last change unavailable";
  const mtimeNs = change.mtimeNs;
  if (!mtimeNs) return "no indexed changes yet";
  const date = new Date(mtimeNs / 1_000_000);
  return Number.isNaN(date.valueOf())
    ? "last change unavailable"
    : `changed ${date.toLocaleDateString()}`;
}

/** The settings index includes disabled Vaults; workspace discovery does not. */
export function VaultSettingsIndex({
  selectedVaultId,
  onSelectVault,
  autoOpenCreation,
  serverAwaySaid = false,
  isAdmin = true,
  removed = null,
}: {
  selectedVaultId: VaultId | null;
  /** `said`: what the page of that Vault says first. */
  onSelectVault: (vaultId: VaultId, said?: string) => void;
  /** Set by `SettingsPage` when navigation carried an "open the creation
   * flow immediately" request — the zero-Vault workspace state (#150)'s
   * `Add a Vault` button lands here rather than rendering its own copy of
   * the flow. */
  autoOpenCreation?: boolean;
  /** The page already says that the server is away, with a Try again that
   * reads this list too, so a list that never loaded adds nothing (#845). */
  serverAwaySaid?: boolean;
  /** Whether the reader can connect a folder of the server. */
  isAdmin?: boolean;
  /** The way to the Vaults that were removed, while there are any. */
  removed?: { count: number; isOpen: boolean; onOpen: () => void } | null;
}) {
  const [recovering, setRecovering] = useState<Record<VaultId, boolean>>({});
  // Why the last Try again on a row failed, in the server's words: the
  // Vault's own page shows the same reason for the same action (#645).
  const [recoveryFailures, setRecoveryFailures] = useState<
    Record<VaultId, string>
  >({});
  const [creationOpen, setCreationOpen] = useState(Boolean(autoOpenCreation));
  // The whole Vault collection, disabled Vaults included, from the one client
  // every surface reads (#198). `recovery` means the persisted registry file
  // itself is unreadable (#150) — distinct from a Vault-level `needs
  // attention` recovery below, it replaces the whole group.
  const {
    allVaults: vaults,
    unreadableVaults: unreadable,
    noteCounts: counts,
    recovery: registryRecovery,
    readState,
    error: discoveryError,
    refresh: loadVaults,
  } = useVaultCollection();

  // Whether the Vaults an admin can't read are unfolded: as last pressed, and
  // until then when one of them is open.
  const [unfolded, setUnfolded] = useState<boolean | null>(null);
  const showsUnreadable =
    unfolded ?? unreadable.some((vault) => vault.vault_id === selectedVaultId);

  // A reason stops describing its Vault once the Vault is running again,
  // brought back from its own page or by an assistant, or gone: a later
  // failure must not show it (#645). Dropped during render, which React
  // settles before painting.
  const staleFailures = Object.keys(recoveryFailures).filter(
    (id) =>
      ![...vaults, ...unreadable].some(
        (vault) => vault.vault_id === id && !vault.enabled,
      ),
  );
  if (staleFailures.length > 0)
    setRecoveryFailures((old) =>
      staleFailures.reduce((next, id) => withoutKey(next, id), old),
    );

  const handleRecover = async (vaultId: VaultId) => {
    setRecovering((old) => ({ ...old, [vaultId]: true }));
    setRecoveryFailures((old) => withoutKey(old, vaultId));
    const result = await recoverPausedVault(vaultId);
    if (result.ok) await loadVaults();
    else
      sayRefusal(result, (message) =>
        setRecoveryFailures((old) => ({ ...old, [vaultId]: message })),
      );
    setRecovering((old) => ({ ...old, [vaultId]: false }));
  };

  if (registryRecovery) {
    return (
      <section className="settings-vault-index" aria-label="Vaults">
        <p className="settings-index-group">Vaults</p>
        <StateBlock
          tone="error"
          title="Vault Registry Unavailable"
          description={`${registryRecovery.message} Nothing was changed, and your Markdown is untouched.`}
          actionLabel="Try again"
          onAction={() => void loadVaults()}
          help={<ContextualHelpLink to={CONTEXTUAL_HELP.registryRecovery} />}
        />
      </section>
    );
  }

  // A failed discovery knows nothing about the registry: an empty group with
  // its Add a Vault action would read as "you have no Vaults" (#333).
  if (readState === "error") {
    if (serverAwaySaid) {
      return null;
    }
    return (
      <section className="settings-vault-index" aria-label="Vaults">
        <p className="settings-index-group">Vaults</p>
        <StateBlock
          tone="error"
          title="Vaults Unavailable"
          description={`${discoveryError ?? "Could not load your Vaults."} Nothing was changed, and your Markdown is untouched.`}
          actionLabel="Try again"
          onAction={() => void loadVaults()}
          help={<ContextualHelpLink to={CONTEXTUAL_HELP.vaultsUnavailable} />}
        />
      </section>
    );
  }

  const row = (vault: VaultSummary, noAccess = false) => {
    const needsRecovery =
      manages(vault) && !vault.enabled && isRecoveryPending(vault.vault_id);
    const failureReason = recoveryFailures[vault.vault_id];
    return (
      <Fragment key={vault.vault_id}>
        <button
          className={`settings-index-item settings-vault-index-item${noAccess ? " vault-access-dim" : ""}`}
          data-active={vault.vault_id === selectedVaultId}
          data-paused={!vault.enabled}
          data-recovery={needsRecovery}
          onClick={() => onSelectVault(vault.vault_id)}
          type="button"
        >
          <span className="settings-index-title">{vault.name}</span>
          {needsRecovery ? (
            <span className="settings-vault-paused settings-vault-needs-attention">
              needs attention
            </span>
          ) : noAccess ? (
            <span className="settings-vault-paused vault-access-none">
              no access
            </span>
          ) : vault.enabled ? (
            <VaultSlot vault={vault} noteCount={counts[vault.vault_id]} />
          ) : (
            <span className="settings-vault-paused">paused</span>
          )}
        </button>
        {needsRecovery ? (
          <div className="settings-recovery-line" role="alert">
            <span>
              This Vault changed but did not start back up.
              {failureReason ? ` ${failureReason}` : null}
            </span>
            <button
              type="button"
              className="settings-mini settings-btn-danger"
              disabled={recovering[vault.vault_id]}
              onClick={() => void handleRecover(vault.vault_id)}
            >
              Try again
            </button>
          </div>
        ) : null}
      </Fragment>
    );
  };
  const own = vaults.filter(isOwn);
  const shared = vaults.filter((vault) => !isOwn(vault));

  return (
    <section className="settings-vault-index" aria-label="Vaults">
      <p className="settings-index-group">Your Vaults</p>
      {own.map((vault) => row(vault))}
      {!isAdmin && readState !== "loading" && vaults.length === 0 ? (
        <p className="vault-access-more">No Vault is shared with you yet.</p>
      ) : null}
      {/* A row in the index, not a link under it: adding a Vault is the last
          entry in the collection this list is, and the underlined link made
          the one thing you cannot select the loudest thing in the list
          (#120). */}
      <button
        className="settings-index-item settings-vault-index-add"
        type="button"
        onClick={() => setCreationOpen(true)}
      >
        <span className="settings-index-title">Add a Vault</span>
      </button>
      {shared.length > 0 ? (
        <>
          <p className="settings-index-group">Shared with you</p>
          {shared.map((vault) => row(vault))}
        </>
      ) : null}
      {unreadable.length > 0 ? (
        <button
          type="button"
          className="settings-link vault-access-more"
          aria-expanded={showsUnreadable}
          onClick={() => setUnfolded(!showsUnreadable)}
        >
          {showsUnreadable
            ? "Hide Vaults you can't read"
            : `Show ${unreadable.length} more you can't read`}
        </button>
      ) : vaults.length > 0 &&
        isAdmin &&
        vaults.every((vault) => vault.access) ? (
        <p className="vault-access-more">You can read every Vault here</p>
      ) : null}
      {showsUnreadable ? unreadable.map((vault) => row(vault, true)) : null}
      {removed && removed.count > 0 ? (
        <button
          type="button"
          className="settings-index-item"
          data-active={removed.isOpen}
          onClick={removed.onOpen}
        >
          <span className="settings-index-title">Removed Vaults</span>
          <span className="settings-index-count">{removed.count}</span>
        </button>
      ) : null}
      {creationOpen ? (
        <AddVault
          isAdmin={isAdmin}
          onClose={() => setCreationOpen(false)}
          onCreated={(vault) => {
            setCreationOpen(false);
            // Every surface picks the new Vault up from the collection
            // client's own refresh; nothing here hands it along.
            void loadVaults();
            onSelectVault(
              vault.vault_id,
              `${vault.name} was added. Only you can open it.`,
            );
          }}
        />
      ) : null}
    </section>
  );
}

/** The dialog that adds a Vault, once it is known whether this server has a
 * place for home folders. */
function AddVault(
  props: Pick<
    Parameters<typeof VaultCreationDialog>[0],
    "isAdmin" | "onClose" | "onCreated"
  >,
) {
  const { page, answered } = useOwnPage();
  return answered ? (
    <VaultCreationDialog
      {...props}
      // Not read: the server says it when there is none.
      homeFolders={page?.home_folders ?? { ready: true }}
      otherAdmins={page?.other_admins ?? []}
    />
  ) : null;
}

function withoutKey<T>(record: Record<VaultId, T>, key: VaultId) {
  const next = { ...record };
  delete next[key];
  return next;
}

const IDENTITY_CHANGE_CONSEQUENCE =
  "This runs as one step: the Vault pauses, the change saves, and the Vault starts back up. It stays out of the sidebar and All Vaults for that moment.";

/** The server's own `registry_revision_conflict` message is an internal
 * diagnostic (`expected registry revision N, current revision is M`), so this
 * page says what it means instead (#338). A Save carries every field of this
 * form, so after a conflict it is not silently re-sent over whatever changed:
 * the page adopts the fresh revision and asks for the Save again. A pause,
 * resume or disconnect carries no form fields, reads the revision fresh, and
 * so only conflicts when something moved in the instant between. */
const SAVE_CONFLICT_MESSAGE =
  "This Vault's settings changed elsewhere since this page opened. Your edits are still here: press Save Vault again to save them over that change.";
const ACTION_CONFLICT_MESSAGE =
  "This Vault changed elsewhere just now. Try again.";
const UNREACHABLE_MESSAGE =
  "Could not reach the server. Check the connection and try again.";

/** A rolled-back change's failure, said to have changed nothing exactly
 * once: some server refusals already open with it (#801). */
function nothingChanged(reason: string) {
  return /^nothing changed\b/i.test(reason)
    ? reason
    : `Nothing changed. ${reason}`;
}

function failureText(payload: Record<string, unknown>, fallback: string) {
  if (payload.code === "registry_revision_conflict")
    return ACTION_CONFLICT_MESSAGE;
  return typeof payload.message === "string" ? payload.message : fallback;
}

/** The recovery-branch half of a conflicted Vault's Git console (ADR-30):
 * publish this Vault's side to a branch, then merge it on the Git host.
 * The outcome arrives on the Vault's `recovery_branch` status, not on the
 * request, so this renders from the summary and only starts the publish. */
function RecoveryBranchPanel({
  vault,
  publishing,
  onPublish,
}: {
  vault: VaultSummary;
  publishing: boolean;
  onPublish: () => void;
}) {
  const [copied, setCopied] = useState(false);
  const status = vault.recovery_branch;
  const branch = recoveryBranchName(vault);
  const url = branch ? recoveryBranchUrl(vault.source, branch) : null;
  const configuredBranch = gitSource(vault.source)?.branch;
  const publishedLine = status?.published_commit
    ? `Published ${status.published_commit.slice(0, 7)}${
        status.published_at ? ` ${formatWhen(status.published_at)}` : ""
      }. Saves made since then are not on the branch until you publish again.`
    : null;
  return (
    <div className="settings-console-recovery">
      <p>
        Publish this Vault&rsquo;s side to its own branch on the remote, merge
        that branch into {configuredBranch ?? "the synced branch"} with your
        usual Git tools, and syncing picks up again by itself. Hatchdoor never
        overwrites or deletes the branch.
      </p>
      {branch ? (
        <div className="settings-console-recovery-branch">
          <code>{branch}</code>
          <button
            type="button"
            className="settings-mini"
            onClick={() => {
              void copyText(branch).then((ok) => setCopied(ok));
            }}
          >
            {copied ? "Copied" : "Copy"}
          </button>
          {url && status?.published_commit ? (
            <a href={url} target="_blank" rel="noreferrer">
              Open on the Git host
            </a>
          ) : null}
        </div>
      ) : null}
      {publishedLine ? <p>{publishedLine}</p> : null}
      {status?.error ? (
        <p role="alert">{describeRecoveryFailure(status.error)}</p>
      ) : null}
      <button
        type="button"
        className="settings-btn"
        disabled={publishing || !vault.enabled}
        onClick={onPublish}
      >
        {status?.published_commit
          ? "Publish again"
          : "Publish my side to a branch"}
      </button>
    </div>
  );
}

const LOCAL_HISTORY_CONSEQUENCE =
  "Local history creates a hidden .git folder inside this Vault's notes folder to hold its history. That folder grows permanently: every image and PDF attached stays in it, even after you delete the file from the Vault.";

/** Settings changed in other sections, which wait there until Settings itself
 * is left. */
type OtherUnsavedSettings = {
  count: number;
  message: string;
  /** A save of theirs, while it runs. */
  runningSave: Promise<LeaveSaveAnswer> | null;
  /** Saves them. Without `opensSection` a refusal leaves this page open. */
  save: (opensSection: boolean) => Promise<LeaveSaveAnswer>;
};

const NOTHING_ELSE_UNSAVED: OtherUnsavedSettings = {
  count: 0,
  message: "",
  runningSave: null,
  save: async () => true,
};

/** Asks before a Vault's page is left with unsaved fields. A move inside
 * Settings asks too: the other sections keep their changes there, this page's
 * go with it (#854). */
function VaultLeaveGuard({
  vaultId,
  otherUnsaved,
  onOthersNotSaved,
  own,
}: {
  vaultId: VaultId;
  otherUnsaved: OtherUnsavedSettings;
  /** The Vault was saved, or had nothing to save, but another section's
   * settings were not. */
  onOthersNotSaved?: () => void;
  /** Absent while the page has no fields on screen. */
  own?: {
    name: string;
    unsaved: boolean;
    runningSave: Promise<LeaveSaveAnswer> | null;
    /** The save is waiting on its own confirmation. */
    confirming: boolean;
    save: () => Promise<boolean>;
  };
}) {
  const holds = own !== undefined && (own.unsaved || own.runningSave !== null);
  const othersLeftBehind = (next: Location, current: Location) =>
    next.pathname === current.pathname ? 0 : otherUnsaved.count;
  return (
    <LeaveGuard
      when={holds || otherUnsaved.count > 0}
      keepsWork={(next, current) =>
        next.pathname === current.pathname &&
        (!holds || new URLSearchParams(next.search).get("vault") === vaultId)
      }
      message={(next, current) => {
        const others = othersLeftBehind(next, current);
        if (own?.runningSave)
          return `Your changes to ${own.name} are still being saved.`;
        if (own?.unsaved)
          return `Your changes to ${own.name}${
            others === 0
              ? ""
              : others === 1
                ? " and one other setting"
                : ` and ${others} other settings`
          } are not saved yet.`;
        return otherUnsaved.message;
      }}
      aside={own?.confirming}
      runningSave={own?.runningSave ?? otherUnsaved.runningSave}
      onSave={async (next, current) => {
        if (holds && !(await own.save())) return false;
        if (othersLeftBehind(next, current) === 0) return true;
        // A page left with fields of its own unsaved stays, and its notice
        // says that another section is not saved (#881).
        const answer = await otherUnsaved.save(!holds);
        if (answer !== true) onOthersNotSaved?.();
        return answer;
      }}
    />
  );
}

export function VaultSettingsDetail({
  vaultId,
  serverIdentity,
  otherUnsaved = NOTHING_ELSE_UNSAVED,
  arrivedWith = null,
  back = null,
  isAdmin = false,
  onDisconnect,
  onLeave = () => {},
  onLeft = onDisconnect,
}: {
  vaultId: VaultId;
  /** `null` when the server's settings did not load, so nobody knows it. */
  serverIdentity: { name: string; email: string } | null;
  /** The router holds one guard at a time, so while this page is open its
   * guard asks for the other sections too. */
  otherUnsaved?: OtherUnsavedSettings;
  /** What the change that brought the reader here did. */
  arrivedWith?: string | null;
  /** The way back to the table this page was opened from. */
  back?: Back | null;
  /** Whether the reader can give the Vault to somebody else. */
  isAdmin?: boolean;
  onDisconnect: () => void;
  /** The reader is about to leave a Vault that was shared with them, and
   * then did. */
  onLeave?: () => void;
  onLeft?: (name: string) => void;
}) {
  // Whose name this server signs with is a setting, which only an admin gets.
  const isVisitor = useIsVisitor();
  const amAdmin = useAmAdmin();
  const {
    allVaults,
    unreadableVaults,
    registryRevision,
    noteCounts,
    readState,
    recovery: registryRecovery,
    error: collectionError,
    refresh: refreshCollection,
  } = useVaultCollection();
  const vaultProjection = useVaultProjection();
  const summary = [...allVaults, ...unreadableVaults].find(
    (item) => item.vault_id === vaultId,
  );
  const readable = !summary || canRead(summary);
  const count = noteCounts[vaultId];
  // The Vault as last heard of, and the fields as they stand. Kept together,
  // because the fields follow each newer record except where they were edited.
  const [page, setPage] = useState<{
    vault: VaultSummary;
    form: VaultForm;
  } | null>(null);
  // The mutation-sequencing token, not a projection of the collection: a
  // pause/edit/un-pause round trip carries the revision each step returned,
  // so it is seeded from the client and then advanced by the responses. It is
  // the base a Save is checked against; a conflict re-reads it (#338).
  const [revision, setRevision] = useState<number | null>(null);
  const [changed, setChanged] = useState<LastChange>({ state: "loading" });
  const [plaqueEditing, setPlaqueEditing] = useState(false);
  // A failure is announced assertively and drawn as one; progress and
  // success stay polite (#338).
  const [notice, setNotice] = useState<{ text: string; alert: boolean } | null>(
    arrivedWith === null ? null : { text: arrivedWith, alert: false },
  );
  const setMessage = (text: string | null) =>
    setNotice(text === null ? null : { text, alert: false });
  const setFailure = (text: string) => setNotice({ text, alert: true });
  /** Why a request was refused, `payload` being its answer. A demo's refusal
   * goes to the corner card: this page has no form to close (#1053). */
  const setRefusal = (payload: { code?: unknown }, text: string) =>
    sayRefusal({ code: payload.code, message: text }, setFailure);
  const [confirmation, setConfirmation] = useState<{
    localHistory: boolean;
    /** Takes the registry revision to save against, or `null` for Cancel. */
    answer: (goAheadFrom: number | null) => void;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const [runningSave, trackSave] = useRunningSave();
  const saving = runningSave !== null;
  const [othersNotSaved, setOthersNotSaved] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [publishing, setPublishing] = useState(false);
  const [recoveryPending, setRecoveryPending] = useState(false);
  const [sharing, setSharing] = useState(false);
  const [giving, setGiving] = useState(false);
  // Set while this page's own Disconnect or Leave runs: the collection may
  // drop the Vault before the request answers, and that is not "disconnected
  // elsewhere".
  const [disconnecting, setDisconnecting] = useState(false);

  const edit = (changes: Partial<VaultForm>) =>
    setPage(
      (current) =>
        current && { ...current, form: { ...current.form, ...changes } },
    );
  const setEnabled = (enabled: boolean) =>
    setPage(
      (current) =>
        current && { ...current, vault: { ...current.vault, enabled } },
    );

  const refreshRecoveryPending = useCallback((next: VaultSummary) => {
    if (next.enabled && isRecoveryPending(next.vault_id)) {
      clearRecoveryPending(next.vault_id);
    }
    setRecoveryPending(!next.enabled && isRecoveryPending(next.vault_id));
  }, []);

  /** Adopts a newer record of the Vault, from the collection or from a pause,
   * resume or disconnect. Fields still being edited keep what was typed
   * (#645); the others follow the record (#854). */
  const adoptVault = useCallback((next: VaultSummary) => {
    setPage((current) => ({
      vault: next,
      form:
        current?.vault.vault_id === next.vault_id
          ? followVault(current.form, current.vault, next)
          : formFromVault(next),
    }));
  }, []);

  const applyVaultState = (next: VaultSummary) => {
    adoptVault(next);
    refreshRecoveryPending(next);
  };

  /** Adopts what a saved edit answered with, and resets the form to it. The
   * fields take no typing while a save runs, so there is none to lose. */
  const applySaved = (next: VaultSummary) => {
    setPage({ vault: next, form: formFromVault(next) });
    refreshRecoveryPending(next);
    setPlaqueEditing(false);
  };

  // The Vault record and its note count come from the collection client; only
  // this Vault's own last-change time is read here, because nothing else in
  // the app wants it. The revision is seeded once per Vault: a later
  // collection refresh must not move the base a Save is checked against.
  const appliedVaultIdRef = useRef<VaultId | null>(null);
  useEffect(() => {
    if (!summary || appliedVaultIdRef.current === vaultId) {
      return;
    }
    appliedVaultIdRef.current = vaultId;
    refreshRecoveryPending(summary);
    setRevision(registryRevision);
  }, [refreshRecoveryPending, registryRevision, summary, vaultId]);

  // The displayed record, though, follows the collection: another writer's
  // change or an SSE revision must not leave this page describing a Vault the
  // Settings index disagrees with. Only a genuinely new collection state is
  // adopted (the client keeps a Vault's identity across a refresh that found
  // nothing new), so a mutation's own fresher response is never overwritten by
  // a collection read that has not caught up yet — and the identity round trip
  // below, which shows its intermediate pause/edit/un-pause states on purpose,
  // is left alone while it runs. A record that arrives mid-round-trip is left
  // unconsumed rather than marked adopted and dropped: the collection keeps a
  // Vault's identity across a refresh that found nothing new, so a record
  // consumed without being applied would never be offered again.
  const adoptedSummaryRef = useRef<VaultSummary | undefined>(undefined);
  useEffect(() => {
    if (!summary || summary === adoptedSummaryRef.current || busy || saving) {
      return;
    }
    adoptedSummaryRef.current = summary;
    adoptVault(summary);
  }, [adoptVault, busy, saving, summary]);

  // Reset on every Vault switch, and a refusal recorded as one: otherwise the
  // previous Vault's date would stay printed under this Vault's name (#338).
  useEffect(() => {
    if (!readable) {
      return;
    }
    let cancelled = false;
    setChanged({ state: "loading" });
    void (async () => {
      const response = await apiFetch(
        `/api/v1/vaults/${vaultId}/recent?limit=1`,
      );
      if (cancelled) return;
      if (!response.ok) {
        setChanged({ state: "unavailable" });
        return;
      }
      const recent = (await response.json()) as {
        data?: Array<{ mtime_ns: number }>;
      };
      if (!cancelled)
        setChanged({ state: "loaded", mtimeNs: recent.data?.[0]?.mtime_ns });
    })().catch(() => {
      if (!cancelled) setChanged({ state: "unavailable" });
    });
    return () => {
      cancelled = true;
    };
  }, [readable, vaultId]);

  // The collection no longer lists the Vault this page was showing: another
  // tab or an agent disconnected it. A known list is evidence; a collection
  // still loading, never read (#333), or read from an unreadable registry
  // (#150, which the index beside this page reports) is not. Nothing is left
  // to save, so the form goes with it (#645).
  const collectionKnown =
    readState !== "loading" && readState !== "error" && !registryRecovery;
  const gone = page !== null && collectionKnown && !summary && !disconnecting;

  // A confirmation still open when the Vault goes has nothing left to confirm,
  // and a leave waiting on its answer would wait for good.
  useEffect(() => {
    if (!gone || !confirmation) return;
    confirmation.answer(null);
    setConfirmation(null);
  }, [confirmation, gone]);

  const unsaved =
    page !== null &&
    manages(page.vault) &&
    !gone &&
    !disconnecting &&
    hasUnsavedChanges(page.vault, page.form);

  // A refusal of the other sections' save may open one of them, so nothing can
  // be typed here while it runs either (#881).
  const fieldsHeld = saving || otherUnsaved.runningSave !== null;

  // With no fields on screen, only the other sections can hold a leave.
  const idleGuard = (
    <VaultLeaveGuard vaultId={vaultId} otherUnsaved={otherUnsaved} />
  );

  // A Vault just added is not in the list yet, so an address that is not there
  // is looked for once more before the page says so.
  const missing = page === null && collectionKnown && !summary;
  const [lookedAgain, setLookedAgain] = useState(false);
  useEffect(() => {
    if (!missing) return;
    let left = false;
    void refreshCollection().finally(() => {
      if (!left) setLookedAgain(true);
    });
    return () => {
      left = true;
    };
  }, [missing, refreshCollection]);

  const wayBack = back ? <BackLink {...back} /> : null;
  if (!page)
    return (
      <div className="settings-main">
        {wayBack}
        {idleGuard}
        {missing && lookedAgain && !collectionError ? (
          <StateBlock
            title="Vault Gone"
            description="This Vault is not shared with you, or it was disconnected."
          />
        ) : (
          <p className="settings-muted">Loading Vault…</p>
        )}
      </div>
    );
  const { vault, form } = page;
  const access = summary?.access ?? vault.access;
  const canManage = manages(vault);
  const changeable = canChange({ ...vault, access });

  if (gone)
    return (
      <div className="settings-main settings-vault-detail">
        {wayBack}
        {idleGuard}
        {canManage ? (
          <StateBlock
            title="Vault Disconnected"
            description={`${vault.name} was disconnected elsewhere, from another tab or by an assistant, so there is nothing left here to save. Its notes and folder are untouched.`}
          />
        ) : (
          <StateBlock
            title="Vault Gone"
            description={`${vault.name} is no longer shared with you, or it was disconnected. Its notes are untouched.`}
          />
        )}
      </div>
    );

  const paused = !vault.enabled;
  const identity =
    form.identityName || form.identityEmail
      ? { name: form.identityName, email: form.identityEmail }
      : null;

  const draftSource = sourceFromForm(vault, form);

  const identityChanged =
    vault.source && draftSource
      ? !sameSourceIdentity(vault.source, draftSource)
      : false;

  const remoteBackedDraft = isRemoteBacked(form.behavior);
  const plaqueFieldsEditable =
    remoteBackedDraft && (vault.source?.type === "local" || plaqueEditing);
  // A save ignores what is typed in these for Local history, so there they are
  // only facts the Vault already holds, if it holds any (#880).
  const plaqueValues = remoteBackedDraft ? form : formFromVault(vault);
  const plaqueRows = PLAQUE_FIELDS.filter(
    ({ field }) =>
      remoteBackedDraft ||
      (form.behavior === "local_history" && plaqueValues[field] !== ""),
  );

  const selectBehavior = (next: GitBehavior) => {
    edit(withBehavior(vault, form, next));
    if (!isRemoteBacked(next)) setPlaqueEditing(false);
  };

  /** The `PATCH` body shared by a plain field save and the identity round
   * trip's edit step — they differ only in which revision they carry, which
   * source they send, and whether the server needs to be told this is an
   * identity change it must otherwise refuse. */
  const editVaultBody = (
    source: VaultSource | undefined,
    expectedRevision: number,
    confirmIdentityChange: boolean,
  ) => ({
    expected_registry_revision: expectedRevision,
    name: form.name,
    source: source ?? vault.source,
    exclude_patterns: parseExcludePatterns(form.exclude),
    https_credentials: credentialsPatch(form),
    ...(confirmIdentityChange ? { confirm_identity_change: true } : {}),
    archive_folder: form.archive || null,
    commit_identity: identity,
  });

  /** A registry-revision conflict means the base this page holds is behind;
   * adopt the current one so the next attempt can succeed rather than
   * re-sending the same stale number forever (#338). */
  const refreshRevision = async () => {
    const fresh = await fetchRegistryRevision();
    if (fresh !== null) setRevision(fresh);
  };

  const mutate = async (
    path: string,
    init: RequestInit,
    {
      conflictMessage = ACTION_CONFLICT_MESSAGE,
      success,
      resetForm = false,
    }: {
      conflictMessage?: string;
      /** What the page says once the server accepted the request. */
      success: string;
      /** Only a saved edit resets the form to the answer; an action that
       * changes the Vault's state keeps what is being typed (#645). */
      resetForm?: boolean;
    },
  ) => {
    setMessage(null);
    const { ok, payload: raw } = await requestJson(path, init);
    const payload = raw as {
      vault?: VaultSummary;
      registry_revision?: number;
      message?: string;
      code?: string;
    };
    if (!ok) {
      if (payload.code === "registry_revision_conflict") {
        // A conflict can be a disconnect elsewhere: re-reading the
        // collection lets the page say so instead of offering a Save that
        // cannot succeed (#645).
        await Promise.all([refreshRevision(), refreshCollection()]);
        setFailure(conflictMessage);
      } else {
        setRefusal(raw, failureText(raw, "This Vault could not be changed."));
      }
      return false;
    }
    if (payload.vault)
      (resetForm ? applySaved : applyVaultState)(payload.vault);
    if (payload.registry_revision !== undefined)
      setRevision(payload.registry_revision);
    setMessage(success);
    return true;
  };

  /** Each way of saving answers whether the save went through. */
  const plainSave = async (source: VaultSource | undefined) => {
    if (revision === null) return false;
    return mutate(
      `/api/v1/vaults/${vaultId}`,
      {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(editVaultBody(source, revision, false)),
      },
      {
        conflictMessage: SAVE_CONFLICT_MESSAGE,
        success: "Saved.",
        resetForm: true,
      },
    );
  };

  /** Pause, resume and disconnect say what to do, not what the fields should
   * be, so they read the revision at the moment of the click, as creation
   * and recovery already do, instead of trusting the one this page opened
   * with (#338). */
  const runAction = async (
    path: (expectedRevision: number) => string,
    init: RequestInit,
    success: string,
  ) => {
    setMessage(null);
    const fresh = await fetchRegistryRevision();
    if (fresh === null) {
      setFailure(UNREACHABLE_MESSAGE);
      return false;
    }
    setRevision(fresh);
    return mutate(path(fresh), init, { success });
  };

  /** Issue #121's round trip: accepting an identity change runs pause, edit
   * and un-pause as one client-orchestrated act, so a settings change never
   * makes a Vault silently disappear from the sidebar. Three distinct
   * failure points, three distinct outcomes: a failed pause has nothing to
   * roll back; a failed edit is rolled back by re-enabling and reporting
   * nothing changed; a failed final un-pause is the one condition allowed to
   * persist across visits. */
  const runIdentityChange = async (
    newSource: VaultSource,
    fromRevision: number,
  ) => {
    setBusy(true);
    setMessage(null);

    const disableResult = await requestJson(
      `/api/v1/vaults/${vaultId}/disable?expected_registry_revision=${fromRevision}`,
      { method: "POST" },
    );
    const disablePayload = disableResult.payload as {
      registry_revision?: number;
      message?: string;
    };
    if (!disableResult.ok || disablePayload.registry_revision === undefined) {
      if (disableResult.payload.code === "registry_revision_conflict") {
        await refreshRevision();
        setFailure(SAVE_CONFLICT_MESSAGE);
      } else {
        setRefusal(
          disableResult.payload,
          disablePayload.message
            ? nothingChanged(disablePayload.message)
            : "Nothing changed — this Vault could not be paused for the edit.",
        );
      }
      return false;
    }
    const pausedRevision = disablePayload.registry_revision;
    setRevision(pausedRevision);
    setEnabled(false);

    const editResult = await requestJson(`/api/v1/vaults/${vaultId}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(editVaultBody(newSource, pausedRevision, true)),
    });
    const editPayload = editResult.payload as {
      vault?: VaultSummary;
      registry_revision?: number;
      message?: string;
      retired_checkout?: RetiredCheckout;
    };
    if (!editResult.ok || editPayload.registry_revision === undefined) {
      const rollback = await recoverPausedVault(vaultId);
      if (rollback.ok) {
        if (rollback.registryRevision !== undefined)
          setRevision(rollback.registryRevision);
        // The refused edit stays in the fields, to be put right.
        if (rollback.vault) applyVaultState(rollback.vault);
        else setEnabled(true);
        setFailure(
          editPayload.message
            ? nothingChanged(
                failureText(editResult.payload, editPayload.message),
              )
            : "Nothing changed.",
        );
      } else {
        markRecoveryPending(vaultId);
        setRecoveryPending(true);
        setFailure(
          "This Vault is paused and could not be restored automatically. Use the button below to bring it back.",
        );
      }
      return false;
    }
    const editedRevision = editPayload.registry_revision;
    setRevision(editedRevision);
    if (editPayload.vault) applySaved(editPayload.vault);

    // Set before the final call: if it fails, the marker is what makes the
    // red-line recovery state survive a reload (issue #121).
    markRecoveryPending(vaultId);
    const enableResult = await requestJson(
      `/api/v1/vaults/${vaultId}/enable?expected_registry_revision=${editedRevision}`,
      { method: "POST" },
    );
    const enablePayload = enableResult.payload as {
      vault?: VaultSummary;
      registry_revision?: number;
    };
    if (!enableResult.ok) {
      setRecoveryPending(true);
      const kept = retiredCheckoutNote(editPayload.retired_checkout);
      setFailure(
        `This Vault changed but Hatchdoor could not turn it back on. It is paused and hidden until you bring it back below.${kept ? ` ${kept}` : ""}`,
      );
      return false;
    }
    clearRecoveryPending(vaultId);
    setRecoveryPending(false);
    // Every step's revision is adopted, the final enable's included, or the
    // next Save carries the edit step's and is refused as a conflict (#645).
    if (enablePayload.registry_revision !== undefined)
      setRevision(enablePayload.registry_revision);
    if (enablePayload.vault) applyVaultState(enablePayload.vault);
    else setEnabled(true);
    setMessage(savedMessage(editPayload.retired_checkout));
    return true;
  };

  /** Runs a save's requests. It ends on a fresh collection read, because one
   * sent before the save, or between its steps, would put the old values back
   * into the fields. */
  const send = (requests: () => Promise<boolean>) => {
    const run = async () => {
      try {
        return await requests();
      } finally {
        await refreshCollection();
        setBusy(false);
      }
    };
    return trackSave(run());
  };

  /** Save Vault and "Save and leave" are the same save. */
  const save = async () => {
    if (!draftSource) return send(() => plainSave(undefined));
    // A demo hides the address, and the server refuses the change.
    if (!isVisitor && missingRequiredRepositoryUrl(draftSource)) {
      setFailure(REPOSITORY_URL_REQUIRED_MESSAGE);
      return false;
    }
    if (identityChanged) {
      const goAheadFrom = await new Promise<number | null>((answer) =>
        setConfirmation({
          localHistory:
            draftSource.type === "existing_git" &&
            draftSource.mode === "local_history",
          answer,
        }),
      );
      if (goAheadFrom === null) return false;
      return send(() => runIdentityChange(draftSource, goAheadFrom));
    }
    return send(() => plainSave(draftSource));
  };

  const answerConfirmation = (goAhead: boolean) => {
    // The revision as it is now: a Pause sent just before may have moved it.
    confirmation?.answer(goAhead ? revision : null);
    setConfirmation(null);
  };

  const handleRecover = async () => {
    setBusy(true);
    setMessage(null);
    const result = await recoverPausedVault(vaultId);
    if (result.ok) {
      setRecoveryPending(false);
      if (result.registryRevision !== undefined)
        setRevision(result.registryRevision);
      if (result.vault) applyVaultState(result.vault);
      setMessage("This Vault is back.");
    } else {
      setRefusal(result, result.message);
    }
    setBusy(false);
  };

  const syncOrRetry = async () => {
    setSyncing(true);
    setMessage(null);
    const healthy = vault.git !== "unavailable";
    const { ok, payload } = await requestJson(
      `/api/v1/vaults/${vaultId}/${healthy ? "sync" : "retry"}`,
      { method: "POST" },
    );
    if (!ok)
      setRefusal(
        payload,
        failureText(payload, "Could not start a Git turn for this Vault."),
      );
    // No re-read here: the refresh publishes the new record and the effect
    // above adopts it, same as any other writer's change.
    await refreshCollection();
    setSyncing(false);
  };

  // A Vault with no Git console still has a Try again when its status
  // offers one, such as a Local Vault whose folder was missing or could not
  // be read: the server looks at the folder again on the spot (#641).
  const retryFolder = async () => {
    setSyncing(true);
    setMessage(null);
    const { ok, payload } = await requestJson(
      `/api/v1/vaults/${vaultId}/retry`,
      { method: "POST" },
    );
    if (ok) setMessage("Hatchdoor checked this Vault's folder again.");
    else
      setRefusal(
        payload,
        readFailureSentence(
          {
            code: typeof payload.code === "string" ? payload.code : null,
            message: failureText(
              payload,
              "Could not check this Vault's folder.",
            ),
          },
          vault,
        ),
      );
    await refreshCollection();
    setSyncing(false);
  };

  const publishRecovery = async () => {
    setPublishing(true);
    setMessage(null);
    const { ok, payload } = await requestJson(
      `/api/v1/vaults/${vaultId}/recovery-branch`,
      { method: "POST" },
    );
    if (ok)
      setMessage(
        "Publishing this Vault's side. The branch appears below once it is on the remote.",
      );
    else
      setRefusal(
        payload,
        failureText(payload, "Could not start publishing this Vault's side."),
      );
    await refreshCollection();
    setPublishing(false);
  };

  const gitFailure: GitFailureDescription | null =
    vault.git !== "unavailable"
      ? null
      : vault.git_error
        ? describeGitFailure(vault.git_error)
        : canManage
          ? null
          : {
              // The reason names folders and addresses of the server.
              label: "sync failed",
              tier: "warn",
              sentence:
                "The last sync of this Vault did not succeed. Its owner and the admins can see why.",
            };
  const consoleVisible =
    vault.git !== "disabled" &&
    (canManage ? vault.source !== undefined : changeable);
  // A Vault with no remote commits and nothing else, so the console must not
  // offer it a sync the backend would only refuse, or claim a remote it does
  // not have (#267). Read off the capability record rather than the Git mode
  // string, and definition-derived, so a failing Vault keeps its own label.
  // The record leaves out what this reader may not do, so an admin who cannot
  // read the Vault goes by its source, and so does a visitor to a demo.
  const remoteBacked =
    vault.capabilities.sync ||
    ((!changeable || isVisitor) &&
      vault.source !== undefined &&
      isRemoteBacked(behaviorOf(vault.source)));
  const actionLabel = gitFailure
    ? "Try again"
    : remoteBacked
      ? "Sync now"
      : "Commit now";
  const conditionHelp = vaultConditionHelp(vault, paused);
  const folderRetry = !paused && !consoleVisible && vault.capabilities.retry;
  const firstDownload = firstDownloadRunning(vault);
  // No sync has said how this Vault is yet, and one is on its way: after a
  // switch of Git behavior that dropped a failure, say (#968).
  const syncPending = remoteBacked && !firstDownload && vault.git === "pending";
  const healthySentence = firstDownload
    ? "Sync starts once the first download is done."
    : syncPending
      ? "Hatchdoor is syncing this Vault. The result shows here when it is done."
      : remoteBacked
        ? "This Vault's Git sync is healthy."
        : "This Vault's Git history is up to date.";

  const slot = vaultProjection.slotFor(vault);
  const conditionShown =
    paused || slot.kind === "condition" || (canManage && readable);

  return (
    <div className="settings-main settings-vault-detail">
      {wayBack}
      <VaultLeaveGuard
        vaultId={vaultId}
        otherUnsaved={otherUnsaved}
        onOthersNotSaved={() => setOthersNotSaved(true)}
        own={{
          name: vault.name,
          unsaved,
          runningSave,
          confirming: confirmation !== null,
          save,
        }}
      />
      <div className="settings-sec-head">
        <div>
          <h2 className="settings-sec-title">{vault.name}</h2>
          <p className="settings-sec-blurb">
            {access ? whose(access) : sourceLabel(vault)}
            {readable ? (
              <>
                {" "}
                · {count === undefined ? <UnknownCount inline /> : count} notes
                · {lastChanged(changed)}
              </>
            ) : null}
          </p>
        </div>
        {/* Save sits in the section head, where every instance section on this
            page keeps it — a Vault is a section like any other (#120). */}
        {canManage ? (
          <div className="settings-sec-actions">
            {access ? (
              <button
                className="settings-btn"
                onClick={() => setSharing(true)}
                type="button"
              >
                Share
              </button>
            ) : null}
            <button
              className="settings-btn settings-btn-hot"
              disabled={revision === null || busy || saving || !unsaved}
              onClick={() => void save()}
              type="button"
            >
              Save Vault
            </button>
          </div>
        ) : null}
      </div>
      {access && !readable ? (
        <CannotRead vault={vault} access={access} onDone={setMessage} />
      ) : null}
      {access && !canManage ? (
        <>
          <YourAccess access={access} />
          <p className="settings-group-label">Who has access</p>
          <AccessList access={access} />
        </>
      ) : access ? (
        <p className="settings-vault-condition">
          <SharedWith grants={access.shared_with} />.{" "}
          <button
            type="button"
            className="settings-link"
            onClick={() => setSharing(true)}
          >
            {access.shared_with.length > 0 ? "Change" : "Share it"}
          </button>
        </p>
      ) : null}
      {canManage && recoveryPending ? (
        <div className="settings-recovery-line" role="alert">
          <span>
            This Vault changed but did not start back up. It is paused and
            hidden until it is back.
          </span>
          <button
            type="button"
            className="settings-mini settings-btn-danger"
            disabled={busy}
            onClick={() => void handleRecover()}
          >
            Try to bring this Vault back
          </button>
        </div>
      ) : null}
      {consoleVisible ? (
        <div className="settings-console settings-git-console">
          <div className="settings-console-cell">
            <span className="settings-console-lbl">
              {remoteBacked ? "Sync" : "History"}
            </span>
            <span className="settings-console-val">
              {gitFailure
                ? gitFailure.label
                : firstDownload
                  ? "Downloading"
                  : syncPending
                    ? "Syncing"
                    : "Healthy"}
            </span>
          </div>
          <div
            className="settings-console-strip"
            data-tier={gitFailure ? gitFailure.tier : "ok"}
          >
            <p>
              {gitFailure ? gitFailure.sentence : healthySentence}{" "}
              <ContextualHelpLink to={gitConsoleHelp(vault)} />
            </p>
            {gitFailure?.files ? (
              <ul className="settings-console-files">
                {gitFailure.files.map((path) => (
                  <li key={path}>{path}</li>
                ))}
                {gitFailure.filesTotal !== undefined &&
                gitFailure.filesTotal > gitFailure.files.length ? (
                  <li>
                    and {gitFailure.filesTotal - gitFailure.files.length} more
                  </li>
                ) : null}
              </ul>
            ) : null}
            {vault.capabilities.publish_recovery ? (
              <RecoveryBranchPanel
                vault={vault}
                publishing={publishing}
                onPublish={() => void publishRecovery()}
              />
            ) : null}
            {changeable ? (
              <button
                type="button"
                className="settings-btn"
                disabled={!vault.enabled || syncing || vault.git === "pending"}
                onClick={() => void syncOrRetry()}
              >
                {actionLabel}
              </button>
            ) : null}
          </div>
        </div>
      ) : null}
      {conditionShown ? (
        <p className="settings-vault-condition">
          {!paused
            ? conditionSentence(slot)
            : canManage
              ? "This Vault is paused. It is kept here so you can turn it back on."
              : "This Vault is paused, so nobody can open its notes for now."}
          {conditionHelp ? (
            <>
              {" "}
              <ContextualHelpLink to={conditionHelp} />
            </>
          ) : null}
          {folderRetry ? (
            <>
              {" "}
              <button
                type="button"
                className="settings-mini"
                disabled={syncing}
                onClick={() => void retryFolder()}
              >
                Try again
              </button>
            </>
          ) : null}
        </p>
      ) : null}
      {notice ? (
        <div
          className={
            notice.alert
              ? "settings-notice settings-notice-err"
              : "settings-notice"
          }
          role={notice.alert ? "alert" : "status"}
        >
          {notice.text}
        </div>
      ) : null}
      {othersNotSaved && otherUnsaved.count > 0 ? (
        <div className="settings-notice settings-notice-err" role="alert">
          What you changed in another section is not saved yet. The list of
          sections marks which one.
        </div>
      ) : null}
      {canManage ? (
        <div className="settings-rows" inert={fieldsHeld}>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Name</span>
              <span className="settings-row-help">
                The name used everywhere this Vault is shown.
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Vault name"
              value={form.name}
              onChange={(event) => edit({ name: event.target.value })}
            />
          </label>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">
                Ignore these files and folders
              </span>
              <span className="settings-row-help">
                Comma-separated patterns left out of this Vault’s search.
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Ignore these files and folders"
              value={form.exclude}
              onChange={(event) => edit({ exclude: event.target.value })}
            />
          </label>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Archive folder</span>
              <span className="settings-row-help">
                Empty uses this server’s archive folder.
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Archive folder"
              value={form.archive}
              onChange={(event) => edit({ archive: event.target.value })}
            />
          </label>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Recorded as (name)</span>
              <span className="settings-row-help">
                Empty uses the server identity.
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Recorded as (name)"
              placeholder={serverIdentity?.name || "server value"}
              value={form.identityName}
              onChange={(event) => edit({ identityName: event.target.value })}
            />
          </label>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Recorded as (email)</span>
              <span className="settings-row-help">
                Empty uses the server identity.
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Recorded as (email)"
              placeholder={serverIdentity?.email || "server value"}
              value={form.identityEmail}
              onChange={(event) => edit({ identityEmail: event.target.value })}
            />
          </label>
        </div>
      ) : null}
      {vault.source ? (
        <div className="settings-plaque" inert={fieldsHeld}>
          <div className="settings-plaque-head-row">
            <p className="settings-plaque-head">Identity</p>
            {remoteBackedDraft && !plaqueFieldsEditable ? (
              <button
                type="button"
                className="settings-mini"
                onClick={() => setPlaqueEditing(true)}
              >
                Edit
              </button>
            ) : null}
          </div>
          <dl>
            <div className="settings-plaque-row">
              <dt>Where this Vault came from</dt>
              <dd>
                {isFolderHidden(vault.source) ? (
                  <>
                    {isFromGit(vault) ? "Cloned from" : "Folder"}{" "}
                    <HiddenInDemo />
                  </>
                ) : (
                  (sourceFolder(vault.source) ?? sourceLabel(vault))
                )}
              </dd>
            </div>
            <div className="settings-plaque-row">
              <dt>Commit identity</dt>
              <dd>
                {vault.commit_identity
                  ? `${vault.commit_identity.name} <${vault.commit_identity.email}>`
                  : serverIdentity
                    ? `${serverIdentity.name || "not set"} <${serverIdentity.email || "not set"}>`
                    : amAdmin === false
                      ? "This server's"
                      : "–"}
              </dd>
            </div>
            {plaqueRows.map(({ name, label, field, unset }) => (
              <div className="settings-plaque-row" key={field}>
                <dt>{name}</dt>
                <dd>
                  {field === "repositoryUrl" &&
                  isHiddenInDemo(vault.source, "repository_url") ? (
                    <HiddenInDemo />
                  ) : plaqueFieldsEditable ? (
                    <input
                      className="settings-input settings-plaque-field"
                      aria-label={label}
                      value={plaqueValues[field]}
                      onChange={(event) =>
                        edit({ [field]: event.target.value })
                      }
                    />
                  ) : (
                    plaqueValues[field] || unset
                  )}
                </dd>
              </div>
            ))}
          </dl>
        </div>
      ) : null}
      {vault.source ? (
        <div className="settings-rows" inert={fieldsHeld}>
          <div className="settings-row">
            <span>
              <span className="settings-row-label">Git behaviour</span>
              <span className="settings-row-help">
                {vault.source.type === "managed_git"
                  ? "How Hatchdoor keeps this checkout's history."
                  : "Whether — and how — this Vault's folder keeps Git history."}
              </span>
              {form.behavior === "no_git" ? (
                <span className="settings-row-help">
                  Without Git, this Vault keeps no record of who changed what.
                  Local history starts one.
                </span>
              ) : null}
            </span>
            <div
              className="settings-segmented"
              role="group"
              aria-label="Git behaviour"
            >
              {behaviorOptions(vault.source).map((item) => (
                <button
                  key={item.id}
                  type="button"
                  aria-pressed={form.behavior === item.id}
                  onClick={() => selectBehavior(item.id)}
                >
                  {item.label}
                </button>
              ))}
            </div>
            {identityChanged ? (
              <p className="settings-row-class">
                Saving this runs the Vault through a pause‑edit‑restart round
                trip.
              </p>
            ) : null}
          </div>
          {remoteBackedDraft ? (
            <>
              <div className="settings-row">
                <span>
                  <span className="settings-row-label">
                    Sign-in
                    {form.signIn === "token" ? (
                      <span
                        className={
                          identityChanged
                            ? "settings-token-state settings-token-state-warn"
                            : "settings-token-state"
                        }
                      >
                        {identityChanged
                          ? "will be cleared"
                          : vault.credential_configured
                            ? "saved"
                            : "none"}
                      </span>
                    ) : null}
                  </span>
                  <span className="settings-row-help">
                    {form.signIn === "token"
                      ? identityChanged
                        ? "This identity change clears the stored token even if left blank. Sign in again afterward if this Vault still needs one."
                        : "Blank means keep."
                      : "No sign-in removes any stored token."}
                  </span>
                </span>
                <div className="settings-choice-stack">
                  <div
                    className="settings-segmented"
                    role="group"
                    aria-label="Sign-in"
                  >
                    <button
                      type="button"
                      aria-pressed={form.signIn === "none"}
                      onClick={() => {
                        edit({ signIn: "none", token: "" });
                      }}
                    >
                      No sign-in
                    </button>
                    <button
                      type="button"
                      aria-pressed={form.signIn === "token"}
                      onClick={() => edit({ signIn: "token" })}
                    >
                      Access token
                    </button>
                  </div>
                  {form.signIn === "token" && isVisitor ? (
                    <SwitchedOffInput label="Repository access token" />
                  ) : form.signIn === "token" ? (
                    <input
                      className="settings-input"
                      type="password"
                      aria-label="Repository access token"
                      value={form.token}
                      onChange={(event) => edit({ token: event.target.value })}
                    />
                  ) : null}
                </div>
              </div>
              {/* #148's AC4 (per-Vault write-debounce) resolved: the legacy
                  HATCHDOOR_GIT_DEBOUNCE_SECONDS concept ("wait N seconds
                  after the last local edit before committing") has no
                  successor in the multi-Vault pipeline, which already
                  coalesces writes through a fixed watcher debounce
                  independent of any per-Vault setting. This schedule field —
                  "how often to check the remote" — is a different question
                  Hatchdoor genuinely has no other way to answer, and is the
                  only per-Vault timing control this ticket adds. #148's AC4
                  is retired with no successor, not folded into this field. */}
              <div className="settings-row">
                <span>
                  <span className="settings-row-label">Sync schedule</span>
                  <span className="settings-row-help">
                    Hatchdoor has no way to be told when something is pushed, so
                    it checks on this schedule.
                  </span>
                </span>
                <div className="settings-inline">
                  <input
                    className="settings-input settings-input-short"
                    type="number"
                    min={MIN_POLL_MINUTES}
                    max={MAX_POLL_MINUTES}
                    aria-label="Sync schedule in minutes"
                    value={form.pollMinutes}
                    onChange={(event) =>
                      edit({ pollMinutes: event.target.value })
                    }
                  />
                  <span className="settings-unit">minutes</span>
                </div>
              </div>
            </>
          ) : null}
        </div>
      ) : null}
      <div className="settings-vault-actions">
        {canManage ? (
          <button
            className="settings-btn"
            disabled={busy}
            onClick={() =>
              void runAction(
                (expected) =>
                  `/api/v1/vaults/${vaultId}/${paused ? "enable" : "disable"}?expected_registry_revision=${expected}`,
                { method: "POST" },
                paused ? "This Vault is back on." : "This Vault is paused.",
              )
            }
            type="button"
          >
            {paused ? "Resume Vault" : "Pause Vault"}
          </button>
        ) : null}
        {changeable ? (
          <button
            className="settings-btn"
            disabled={paused}
            onClick={() =>
              void mutate(
                `/api/v1/vaults/${vaultId}/refresh`,
                { method: "POST" },
                { success: "Rebuilding this Vault's search index." },
              )
            }
            type="button"
          >
            Rebuild search index
          </button>
        ) : null}
        {isAdmin && canManage && access ? (
          <button
            className="settings-btn"
            disabled={busy || saving}
            onClick={() => setGiving(true)}
            type="button"
          >
            Give to someone else
          </button>
        ) : null}
        {canManage ? (
          <button
            className="settings-btn settings-btn-danger"
            disabled={busy}
            onClick={async () => {
              setDisconnecting(true);
              if (
                await runAction(
                  (expected) =>
                    `/api/v1/vaults/${vaultId}?expected_registry_revision=${expected}`,
                  { method: "DELETE" },
                  "This Vault was disconnected.",
                )
              )
                onDisconnect();
              else setDisconnecting(false);
            }}
            type="button"
          >
            Disconnect Vault
          </button>
        ) : access ? (
          <LeaveVault
            vault={vault}
            access={access}
            onLeave={() => {
              setDisconnecting(true);
              onLeave();
            }}
            onStayed={() => setDisconnecting(false)}
            onLeft={() => onLeft(vault.name)}
            onStillIn={setMessage}
          />
        ) : null}
      </div>
      {/* Said before the click, not after it: the word "disconnect" carries no
          promise about the notes on disk, and this is the only place that can
          make one (#120). */}
      {canManage ? (
        <p className="settings-vault-disconnect-note">
          Disconnecting removes this Vault for you and for everyone it is shared
          with. It never deletes your notes, the folder or its history
          {access ? ", and an admin can bring it back" : ""}.
        </p>
      ) : null}
      {access && !canManage ? <CannotLeave access={access} /> : null}
      {access && canManage && sharing ? (
        <ShareVault
          vault={vault}
          access={access}
          onClose={() => setSharing(false)}
        />
      ) : null}
      {access && giving ? (
        <GiveVault
          vault={vault}
          access={access}
          onGiven={setMessage}
          onClose={() => setGiving(false)}
        />
      ) : null}
      {confirmation ? (
        <SettingsModal
          label="Before this is saved"
          onClose={() => answerConfirmation(false)}
        >
          <h3>Before this is saved</h3>
          <p>{IDENTITY_CHANGE_CONSEQUENCE}</p>
          {confirmation.localHistory ? (
            <p>{LOCAL_HISTORY_CONSEQUENCE}</p>
          ) : null}
          {vault.credential_configured ? (
            <p>
              Its stored access token will be cleared — sign in again afterward
              if this Vault still needs one.
            </p>
          ) : null}
          <div className="settings-modal-actions">
            <button
              type="button"
              className="settings-btn"
              onClick={() => answerConfirmation(false)}
            >
              Cancel
            </button>
            <button
              type="button"
              className="settings-btn settings-btn-hot"
              onClick={() => answerConfirmation(true)}
            >
              Go ahead
            </button>
          </div>
        </SettingsModal>
      ) : null}
    </div>
  );
}
