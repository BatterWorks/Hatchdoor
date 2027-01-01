/**
 * Pure Git-behaviour logic for a Vault's settings page (issue #149), plus the
 * client-only "changed but did not restart" recovery marker (issue #121).
 * Split out of `VaultSettingsIndex.tsx` because a file that exports anything
 * besides React components breaks Fast Refresh
 * (`react-refresh/only-export-components`).
 */

import { apiFetch } from "../../api/api";
import { isHiddenInDemo } from "../../lib/visiting";
import type {
  VaultId,
  VaultRuntimeError,
  VaultRuntimeErrorDetail,
  VaultSource,
  VaultSummary,
} from "../../types";
import { fetchRegistryRevision } from "../../vaults";

/** `apiFetch` throws on a network failure, a timeout, or an aborted request
 * — not just on a non-2xx response. The identity round trip below needs to
 * tell "the server refused this step" and "this step never reached the
 * server" apart from every OTHER step's perspective (so it knows whether to
 * roll back or leave the Vault's already-changed state alone), which is only
 * possible if a network failure is turned into an ordinary `ok: false`
 * result rather than an uncaught rejection that would otherwise skip the
 * rest of the round trip's rollback/recovery logic entirely. */
export async function requestJson(
  path: string,
  init?: RequestInit,
): Promise<{ ok: boolean; payload: Record<string, unknown> }> {
  try {
    const response = await apiFetch(path, init);
    const payload = (await response.json().catch(() => ({}))) as Record<
      string,
      unknown
    >;
    return { ok: response.ok, payload };
  } catch {
    return {
      ok: false,
      payload: {
        message:
          "Could not reach the server. Check the connection and try again.",
      },
    };
  }
}

/** The choice this page's segmented control offers, independent of
 * `VaultGitMode`: `no_git` is Local Git behaviour, not a `VaultSource` type
 * of its own. */
export type GitBehavior = "no_git" | "local_history" | "pull_only" | "two_way";

export const DEFAULT_POLL_MINUTES = 1440;
export const MAX_POLL_MINUTES = 1440;
export const MIN_POLL_MINUTES = 1;

/** What a Vault is. */
/** Whether Hatchdoor downloaded it from a Git address. */
export const isFromGit = ({ source, downloaded }: VaultSummary): boolean =>
  downloaded === true || source?.type === "managed_git";

export function sourceLabel(vault: VaultSummary): string {
  const { source } = vault;
  if (!source) return "Vault source";
  if (isFromGit(vault)) return "Downloaded from Git";
  if (source.type === "local") return "A folder on this server";
  return "An existing Git folder";
}

/** The folder a Vault is in, where the reader is told it. */
export function sourceFolder(source: VaultSource): string | undefined {
  if (source.type === "local") return source.path;
  return source.type === "existing_git" ? source.repository_path : undefined;
}

/** Whether a public demo keeps that folder from its visitors. */
export const isFolderHidden = (source: VaultSource): boolean =>
  isHiddenInDemo(source, "path") || isHiddenInDemo(source, "repository_path");

/** Issue #121: what the record stores is two facts (where the folder came
 * from, and what Git does with it), not one four-valued field. This reads
 * the second fact back off a source. */
export function behaviorOf(source: VaultSource): GitBehavior {
  if (source.type === "local") return "no_git";
  return source.mode;
}

/** The behaviours legal for this Vault: four on a folder you own (`local`/
 * `existing_git`), two on one Hatchdoor cloned (`managed_git`) — a cloned
 * folder always has a remote, so the registry rejects `local_history` for it
 * (`normalize_structural_source` in `src/vault_registry.rs`). Illegal
 * options are absent, not greyed (issue #121). */
export function behaviorOptions(
  source: VaultSource,
): { id: GitBehavior; label: string }[] {
  const remote = [
    { id: "pull_only" as const, label: "Pull-only" },
    { id: "two_way" as const, label: "Two-way" },
  ];
  if (source.type === "managed_git") return remote;
  return [
    { id: "no_git" as const, label: "No Git" },
    { id: "local_history" as const, label: "Local history" },
    ...remote,
  ];
}

/** Rebuilds `source` for a chosen behaviour. Moving among the three Git
 * behaviours on the same folder (or between Pull-only and Two-way on a
 * cloned one) only ever swaps `mode`. Moving between No Git and any Git
 * behaviour swaps the source `type` itself — the one boundary the registry
 * treats as a different Vault (`same_source_identity`,
 * `src/vault_registry.rs`) — carrying the folder's own location across as
 * the new type's identifying field. */
export function buildSourceForBehavior(
  current: VaultSource,
  behavior: GitBehavior,
): VaultSource {
  if (current.type === "managed_git") {
    return behavior === "pull_only" || behavior === "two_way"
      ? { ...current, mode: behavior }
      : current;
  }
  if (behavior === "no_git") {
    const path =
      current.type === "local" ? current.path : current.repository_path;
    return { type: "local", path };
  }
  if (current.type === "local") {
    return {
      type: "existing_git",
      repository_path: current.path,
      repository_url: undefined,
      branch: undefined,
      vault_subdirectory: undefined,
      mode: behavior,
      poll_interval_secs: DEFAULT_POLL_MINUTES * 60,
    };
  }
  return { ...current, mode: behavior };
}

/** The three identity-bearing fields the plaque's affordance opens into
 * fields, applied to whichever source `buildSourceForBehavior` produced.
 * `repository_path` (an existing-Git Vault's own folder) is never edited
 * here — it is the identity fact the plaque states, not a choice.
 * `pollMinutes` is `null` for an interval nobody edited: `base` keeps its own
 * seconds, which the API allows to be more than this page can show (#880). */
export function withIdentityFields(
  base: VaultSource,
  fields: {
    repositoryUrl: string;
    branch: string;
    subdirectory: string;
    pollMinutes: number | null;
  },
): VaultSource {
  if (base.type === "local") return base;
  const branch = fields.branch.trim() || undefined;
  const vault_subdirectory = fields.subdirectory.trim() || undefined;
  // The floor only moves an interval saved under Local history, the one
  // behaviour the registry holds to no minimum. The ceiling only moves one
  // JavaScript cannot hold exactly, which the server could refuse.
  const poll_interval_secs =
    fields.pollMinutes === null
      ? Math.min(
          Number.MAX_SAFE_INTEGER,
          Math.max(MIN_POLL_MINUTES * 60, base.poll_interval_secs),
        )
      : clampPollMinutes(String(fields.pollMinutes)) * 60;
  if (base.type === "managed_git") {
    return {
      ...base,
      repository_url: fields.repositoryUrl.trim(),
      branch,
      vault_subdirectory,
      poll_interval_secs,
    };
  }
  if (base.mode === "local_history") return base;
  return {
    ...base,
    repository_url: fields.repositoryUrl.trim() || undefined,
    branch,
    vault_subdirectory,
    poll_interval_secs,
  };
}

/** A folder within the repository the way the registry stores it
 * (`normalize_relative_subdirectory`): no doubled or trailing slash. A path it
 * refuses, one that starts with `/` or `./`, is left alone for it to refuse. */
export function normalizeSubdirectory(raw: string): string {
  const path = raw.trim();
  if (/^\.?(\/|$)/.test(path)) return path;
  return path
    .split("/")
    .filter((part) => part !== "" && part !== ".")
    .join("/");
}

/** The fields `src/vault_registry.rs`'s `same_source_identity` compares —
 * everything but `mode` and `poll_interval_secs`, with the folder as it is
 * stored. Two sources with the same identity never need the Vault paused or a
 * confirmation to move between. */
function sourceIdentity(source: VaultSource): readonly unknown[] {
  if (source.type === "local") return ["local", source.path];
  if (source.type === "existing_git")
    return [
      "existing_git",
      source.repository_path,
      source.repository_url ?? null,
      source.branch ?? null,
      normalizeSubdirectory(source.vault_subdirectory ?? "") || null,
    ];
  return [
    "managed_git",
    source.repository_url,
    source.branch ?? null,
    normalizeSubdirectory(source.vault_subdirectory ?? "") || null,
  ];
}

export function sameSourceIdentity(a: VaultSource, b: VaultSource): boolean {
  const first = sourceIdentity(a);
  const second = sourceIdentity(b);
  return (
    first.length === second.length &&
    first.every((value, index) => value === second[index])
  );
}

/** Whether the chosen behaviour talks to a remote at all — the schedule,
 * sign-in and sync console only apply then (issue #121: "the schedule and
 * sync stop depending on which kind of folder a Vault is"). */
export function isRemoteBacked(behavior: GitBehavior | null): boolean {
  return behavior === "pull_only" || behavior === "two_way";
}

export const REPOSITORY_URL_REQUIRED_MESSAGE =
  "A repository is required for this behaviour.";

/** Whether `source` is missing a `repository_url` its own Git behaviour
 * requires — the one structural rule `normalize_structural_source`
 * (`src/vault_registry.rs`) enforces for both `existing_git` and
 * `managed_git` (never `local`, which has no `mode`). Shared by
 * `VaultSettingsDetail.handleSave`'s edit-flow guard and the create flow's
 * `validateCreateSource` so the rule and its message can't quietly diverge
 * between the two. */
export function missingRequiredRepositoryUrl(source: VaultSource): boolean {
  return (
    source.type !== "local" &&
    source.mode !== "local_history" &&
    !source.repository_url
  );
}

export function clampPollMinutes(raw: string): number {
  const parsed = Number.parseInt(raw, 10);
  if (!Number.isFinite(parsed)) return DEFAULT_POLL_MINUTES;
  return Math.min(MAX_POLL_MINUTES, Math.max(MIN_POLL_MINUTES, parsed));
}

/** The comma-separated `exclude_patterns` input parser shared by the create
 * (issue #157) and edit flows, so a pattern list typed either place is
 * normalized identically rather than by two independently maintained
 * `split(",").map(trim).filter(Boolean)` calls. */
export function parseExcludePatterns(raw: string): string[] {
  return raw
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
}

export type GitFailureTier = "warn" | "error";
export type GitFailureDescription = {
  label: string;
  tier: GitFailureTier;
  sentence: string;
  files?: string[];
  filesTotal?: number;
};

/** Issue #638: everything else was committed (and, for a Vault with a
 * remote, synchronized); only the listed files were left out. A warning, not
 * an error, because the rest of the Vault is safe. */
const UNSUPPORTED_FILE_NAMES = {
  label: "unreadable file names",
  tier: "warn" as const,
  files: true,
  sentence: () =>
    "Hatchdoor committed everything else, but left out the files below because their names are not valid UTF-8 text. They are still on disk. Rename them, then press Try again.",
};

/** Issue #969: committed around, like the ones above. */
const UNREADABLE_FILES = {
  label: "cannot open files",
  tier: "warn" as const,
  files: true,
  sentence: () =>
    "Hatchdoor committed everything else, but it is not allowed to open the files or folders below, or the disk failed. It left them as they were last committed, and deleted nothing. Let it read them again, then press Try again.",
};
const NESTED_REPOSITORY = {
  label: "repository inside the Vault",
  tier: "warn" as const,
  files: true,
  sentence: () =>
    "Hatchdoor committed everything else, but left out the folders below because Git treats each one as a repository of its own. Their files are still on disk. Move them out of this Vault, or make them ordinary folders, then press Try again.",
};

/** Issue #121's nine failures, verbatim from its resolution: "the
 * destination is invalid, the remote is unreachable, authentication failed,
 * validation failed, the install failed, the working copy is dirty, a
 * pull-only checkout has local commits, there is a content conflict, and a
 * push race was exhausted." Each sentence says what happened, what was not
 * lost, and the single thing that clears it — this page owns the words, the
 * server sends only the code (matching this page's own reindex/git-init
 * confirmation copy in `SettingsPage.tsx`). */
const GIT_FAILURE_COPY: Record<
  string,
  {
    label: string;
    tier: GitFailureTier;
    files: boolean;
    sentence: (detail: VaultRuntimeErrorDetail | undefined) => string;
  }
> = {
  managed_git_destination_invalid: {
    label: "invalid destination",
    tier: "error",
    files: false,
    sentence: () =>
      "The folder or subfolder configured for this Vault is not usable. Nothing in this Vault was touched. Fix the repository, branch or folder above, then press Try again.",
  },
  managed_git_remote_unreachable: {
    label: "remote unreachable",
    tier: "warn",
    files: false,
    sentence: () =>
      "Hatchdoor could not reach this Vault's remote. Nothing was lost — this often clears on its own. Press Try again.",
  },
  managed_git_authentication_failed: {
    label: "sign-in failed",
    tier: "error",
    files: false,
    sentence: () =>
      "This Vault's remote rejected its sign-in. Nothing was lost. Save a new access token below, then press Try again.",
  },
  managed_git_validation_failed: {
    label: "validation failed",
    tier: "error",
    files: false,
    sentence: () =>
      "This Vault's Git setup failed a check before anything was touched. Nothing was lost. Review the repository, branch and folder above, then press Try again.",
  },
  managed_git_install_failed: {
    label: "install failed",
    tier: "error",
    files: false,
    sentence: () =>
      "Hatchdoor could not put this Vault's freshly cloned files in place. Nothing already in this Vault was touched. Press Try again.",
  },
  managed_git_dirty_working_copy: {
    label: "local edits",
    tier: "error",
    files: true,
    sentence: () =>
      "The files below are edited locally in a way Hatchdoor is not sure how to reconcile. Nothing was lost — the edits are still there. Deal with the listed files, then press Try again.",
  },
  managed_git_pull_only_local_commits: {
    label: "unpushed commits",
    tier: "warn",
    files: false,
    sentence: (detail) => {
      const ahead =
        detail?.kind === "local_commits_ahead" ? detail.ahead : undefined;
      const count =
        ahead === undefined
          ? "Local commits"
          : `${ahead} local commit${ahead === 1 ? "" : "s"}`;
      return `This pull-only Vault has ${count} Hatchdoor is not allowed to push. Nothing was lost. Push or discard them outside Hatchdoor, then press Try again.`;
    },
  },
  managed_git_conflict: {
    label: "conflict",
    tier: "error",
    files: true,
    sentence: () =>
      "The files below conflict between this Vault and its remote. Nothing was lost; both versions still exist. Publish this Vault's side to a branch and merge it on your Git host, then press Try again.",
  },
  managed_git_push_race_exhausted: {
    label: "push race",
    tier: "warn",
    files: false,
    sentence: () =>
      "Too many pushes landed on this Vault's remote at once and Hatchdoor gave up retrying. Nothing was lost. Press Try again.",
  },
  // Issue #323 adds two failures to the nine above. A refused push's server
  // message carries the remote's own reason (a protected branch, a hook),
  // which the Git console already prints beneath this sentence.
  managed_git_push_rejected: {
    label: "push refused",
    tier: "error",
    files: false,
    sentence: () =>
      "This Vault's remote refused Hatchdoor's push, so nothing reached it. Nothing local was lost. Check the remote's reason below, change its rules or the branch above, then press Try again.",
  },
  managed_git_operation_in_progress: {
    label: "unfinished merge",
    tier: "error",
    files: true,
    sentence: () =>
      "This Vault's Git checkout is part-way through a merge or similar operation, so Hatchdoor committed and pushed nothing. Finish or abort it with Git in the checkout, then press Try again.",
  },
  // Issue #638. A branch the remote lacks is found only after a full
  // download, so the server stops retrying until someone fixes the name.
  managed_git_branch_not_found: {
    label: "branch not found",
    tier: "error",
    files: false,
    sentence: () =>
      "This Vault's remote has no branch with the name set above, so nothing was downloaded. Nothing was lost. Correct the branch name, or create the branch on your Git host, then press Try again.",
  },
  // Issues #863 and #890. One code covers a file left out of a commit, one
  // the checkout holds and one only the remote holds. The list of files does
  // not say which it is, and a restart drops it, so the sentence covers all.
  managed_git_file_too_large: {
    label: "file too large",
    tier: "error",
    files: true,
    sentence: () =>
      "This sync met a file of 2 GiB or more, which Hatchdoor cannot sync. Nothing was lost. If you added or changed it in this Vault, Hatchdoor left it out and committed the rest: move it out of the repository or make it smaller. If a commit already holds it at that size, pull and push in the checkout with Git itself. If only the remote holds it, take it out of the repository's history. Then press Try again.",
  },
  managed_git_unsupported_file_names: UNSUPPORTED_FILE_NAMES,
  existing_git_local_history_unsupported_file_names: UNSUPPORTED_FILE_NAMES,
  managed_git_unreadable_files: UNREADABLE_FILES,
  existing_git_local_history_unreadable_files: UNREADABLE_FILES,
  managed_git_nested_repository: NESTED_REPOSITORY,
  existing_git_local_history_nested_repository: NESTED_REPOSITORY,
  // Issue #678. The Vault's own `.git` is gone; Hatchdoor no longer falls
  // back to a repository that happens to enclose the folder.
  existing_git_local_history_repository_missing: {
    label: "repository missing",
    tier: "error",
    files: false,
    sentence: () =>
      "This Vault's Git repository is missing from its folder, so Hatchdoor committed nothing. Your notes are untouched. Put the repository's .git folder back, or start a new history there with git init, then press Try again.",
  },
};

export function describeGitFailure(
  error: VaultRuntimeError,
): GitFailureDescription {
  const copy = GIT_FAILURE_COPY[error.code];
  if (!copy) {
    return {
      label: "sync failed",
      tier: "error",
      sentence: error.message
        ? `Something unexpected stopped this Vault's sync: ${error.message} Press Try again.`
        : "Something unexpected stopped this Vault's sync. Press Try again.",
    };
  }
  const description: GitFailureDescription = {
    label: copy.label,
    tier: copy.tier,
    sentence: copy.sentence(error.detail),
  };
  if (copy.files && error.detail?.kind === "affected_paths") {
    description.files = error.detail.paths;
    description.filesTotal = error.detail.total;
  }
  return description;
}

/** The Git half of a Vault's source, or `undefined` for a plain folder. */
export function gitSource(
  source: VaultSource | undefined,
): Exclude<VaultSource, { type: "local" }> | undefined {
  return source?.type === "local" ? undefined : source;
}

/** The branch a Vault's side of a conflict is published to (ADR-30): the one
 * the last publish reported, else the name the server will use. That name is
 * `recovery_branch_name` in `src/git/managed_sync.rs`, built from the
 * configured branch and the Vault's ID. `null` when the branch is not
 * configured and nothing has been published yet, since only the server knows
 * the branch a clone resolved. */
export function recoveryBranchName(vault: VaultSummary): string | null {
  if (vault.recovery_branch?.branch) return vault.recovery_branch.branch;
  const branch = gitSource(vault.source)?.branch;
  return branch ? `hatchdoor-recovery/${branch}/${vault.vault_id}` : null;
}

/** A link to `branch` on the remote's web view, for an HTTPS remote. Built
 * as `<repository>/tree/<branch>`, which GitHub, Forgejo, Gitea and GitLab
 * all answer; any other host gets the name alone. */
export function recoveryBranchUrl(
  source: VaultSource | undefined,
  branch: string,
): string | null {
  const url = gitSource(source)?.repository_url;
  if (!url) return null;
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  if (parsed.protocol !== "https:" || parsed.username || parsed.password)
    return null;
  const repository = `${parsed.origin}${parsed.pathname}`
    .replace(/\/+$/, "")
    .replace(/\.git$/, "");
  return `${repository}/tree/${branch.split("/").map(encodeURIComponent).join("/")}`;
}

/** What each way a publish can publish nothing says, keyed by code like
 * `GIT_FAILURE_COPY` above. */
const RECOVERY_FAILURE_COPY: Record<
  string,
  (error: VaultRuntimeError) => string
> = {
  managed_git_recovery_diverged: () =>
    "Someone added commits to this branch on the remote, so Hatchdoor left it alone. Merge it as it is, or delete it on your Git host and publish again.",
  managed_git_recovery_push_rejected: (error) =>
    `The remote refused the branch, so nothing was published. ${error.message}`,
  managed_git_authentication_failed: () =>
    "The remote rejected this Vault's sign-in, so nothing was published. Check the token under Sign-in.",
  managed_git_remote_unreachable: () =>
    "Hatchdoor could not reach the remote, so nothing was published. Try again in a moment.",
  managed_git_file_too_large: () =>
    "The branch would carry a file of 2 GiB or more, which Hatchdoor cannot read, so nothing was published. Push it from the checkout with Git itself.",
  capability_unavailable: () =>
    "This Vault's sync was no longer stopped on a conflict, so there was nothing to publish.",
};

/** The sentence for a publish that published nothing. */
export function describeRecoveryFailure(error: VaultRuntimeError): string {
  const copy = RECOVERY_FAILURE_COPY[error.code];
  return copy ? copy(error) : `Nothing was published: ${error.message}`;
}

/** The one condition allowed to persist across visits (issue #121): a Vault
 * whose final un-pause failed after an identity edit already went through is
 * changed and invisible until someone brings it back. There is no backend
 * flag for this — the registry has no concept of "wanted enabled but
 * couldn't" — so this page remembers it itself. */
const RECOVERY_KEY_PREFIX = "hatchdoor:vault-recovery:";

function recoveryKey(vaultId: VaultId): string {
  return `${RECOVERY_KEY_PREFIX}${vaultId}`;
}

export function markRecoveryPending(vaultId: VaultId): void {
  try {
    localStorage.setItem(recoveryKey(vaultId), "1");
  } catch {
    // Ignore storage failures — the in-memory state still drives this visit.
  }
}

export function clearRecoveryPending(vaultId: VaultId): void {
  try {
    localStorage.removeItem(recoveryKey(vaultId));
  } catch {
    // Ignore.
  }
}

export function isRecoveryPending(vaultId: VaultId): boolean {
  try {
    return localStorage.getItem(recoveryKey(vaultId)) === "1";
  } catch {
    return false;
  }
}

/** The current `expected_registry_revision`, read fresh through the collection
 * client rather than trusted from whenever a caller last looked — every
 * mutation that needs a revision (pause recovery, Vault creation) reads it
 * immediately before acting, since the registry can change between when a form
 * opens and when it submits. Re-exported here so a settings caller reaches the
 * whole Git-behaviour vocabulary through one module. */
export { fetchRegistryRevision };

/** The single recovery action: re-enable with whatever revision is current
 * right now, since the marker may be read on a visit long after the failure.
 * Shared by the index's management entry and a Vault's own page. */
export async function recoverPausedVault(vaultId: VaultId): Promise<{
  ok: boolean;
  /** Of a refusal. */
  code?: string;
  message: string;
  vault?: VaultSummary;
  /** The registry revision the enable produced, for a page that sequences
   * its next mutation on it (#645). */
  registryRevision?: number;
}> {
  const registryRevision = await fetchRegistryRevision();
  if (registryRevision === null)
    return {
      ok: false,
      message: "Could not check this Vault's status. Try again.",
    };
  const result = await requestJson(
    `/api/v1/vaults/${vaultId}/enable?expected_registry_revision=${registryRevision}`,
    { method: "POST" },
  );
  const payload = result.payload as {
    vault?: VaultSummary;
    code?: string;
    message?: string;
    registry_revision?: number;
  };
  if (!result.ok)
    return {
      ok: false,
      code: payload.code,
      message: payload.message ?? "This Vault is still paused. Try again.",
    };
  clearRecoveryPending(vaultId);
  return {
    ok: true,
    message: "This Vault is back.",
    vault: payload.vault,
    registryRevision: payload.registry_revision,
  };
}

/** What an identity change of a managed checkout set aside (#639): the old
 * checkout moves to an archive in Hatchdoor's state folder and the Vault
 * clones its new remote afresh. */
export type RetiredCheckout = {
  archive: string;
  committed: boolean;
  unpushed_commits: number;
};

/** Where an identity change kept the old checkout and what only it holds,
 * or nothing when no checkout was set aside. */
export function retiredCheckoutNote(
  retired: RetiredCheckout | undefined,
): string {
  if (!retired) return "";
  const committed = retired.committed
    ? " Notes not yet committed were committed there first."
    : "";
  const unpushed =
    retired.unpushed_commits === 0
      ? ""
      : retired.unpushed_commits === 1
        ? " It holds 1 commit the old remote never received."
        : ` It holds ${retired.unpushed_commits} commits the old remote never received.`;
  return `The previous checkout was kept in Hatchdoor's state folder at ${retired.archive}.${committed}${unpushed}`;
}

export function savedMessage(retired: RetiredCheckout | undefined): string {
  const note = retiredCheckoutNote(retired);
  return note ? `Saved. ${note}` : "Saved.";
}
