import type { ReadFailure } from "../api/apiError";
import type { VaultId, VaultScope, VaultSummary } from "../types";

/** `count` is `null` when the note count is not known: the stats read has not
 * answered yet, failed, or left this Vault out of a partial answer. Unknown is
 * never rendered or announced as 0 (#333). */
export type VaultSlotState =
  | { kind: "count"; count: number | null }
  | { kind: "indexing" }
  /** Browsable but not yet searchable: a real note count, plus a marker that
   * search is still building. Its own kind rather than a `condition` because
   * nothing is wrong — the Vault is usable, just not by search yet. */
  | { kind: "count-pending-search"; count: number | null; sentence: string }
  /** Indexing is queued behind another Vault's, or paused to let one
   * through (ADR-35). Nothing is wrong and nothing is moving, so it is a
   * still word, not a condition and not a shimmer. */
  | { kind: "waiting"; sentence: string }
  | {
      kind: "condition";
      word: string;
      tier: "warn" | "error";
      sentence: string;
    };

export type VaultAggregate =
  | { kind: "count"; count: number }
  | {
      kind: "shortfall";
      participating: number;
      total: number;
      tier: "warn" | "error";
    };

/** The browsing scope's display name: `All Vaults`, or the narrowed Vault's
 * own name — shared by the desktop Scope zone (#138) and the mobile scope
 * row (#145), the two chrome surfaces that name the current scope. */
export function scopeName(scope: VaultScope, vaults: VaultSummary[]): string {
  if (scope === "all") {
    return "All Vaults";
  }
  return vaults.find((vault) => vault.vault_id === scope)?.name ?? "All Vaults";
}

/** In demo mode a condition's sentence is always this fallback, never the
 * Vault's own runtime message — nobody reading it is in a position to act on
 * an operator-facing diagnostic, so the generic, instruction-free sentence is
 * the only one shown (#152). */
function slotSentence(
  demoMode: boolean,
  serverMessage: string | undefined,
  fallback: string,
): string {
  return demoMode ? fallback : (serverMessage ?? fallback);
}

/** In demo mode nobody is waiting on the read-only visitor, so the red tier
 * — reserved for something the app is not already handling — never appears;
 * everything clamps to amber (#152). */
function slotTier(demoMode: boolean, tier: "warn" | "error"): "warn" | "error" {
  return demoMode ? "warn" : tier;
}

/** The folder of its repository a Vault is kept in, or `""` for all of it. */
function insideFolder(subdirectory?: string): string {
  return subdirectory?.replace(/^\/+|\/+$/g, "") ?? "";
}

/** A Git checkout's Vault folder: the repository, or the folder in it the
 * Vault is kept in. */
function joinedPath(repository: string, subdirectory?: string): string {
  const inside = insideFolder(subdirectory);
  return inside ? `${repository.replace(/\/+$/, "")}/${inside}` : repository;
}

const SUBFOLDER_MISSING =
  "This Vault's folder is not in the downloaded Git repository. Check the subfolder in this Vault's settings.";

/** Whether Hatchdoor downloaded this Vault from Git itself, into its own state
 * folder or into a home folder. */
const isDownloaded = (vault: VaultSummary): boolean =>
  vault.source?.type === "managed_git" || vault.downloaded === true;

/** Whether a Vault downloaded from Git is kept in a subfolder of it. */
function keptInSubfolder(vault: VaultSummary): boolean {
  return (
    isDownloaded(vault) &&
    vault.source?.type !== "local" &&
    insideFolder(vault.source?.vault_subdirectory) !== ""
  );
}

/** Whether Git refused the checkout of a Vault kept in a subfolder of it. The
 * code covers a switched branch or remote too, so on its own this does not say
 * the subfolder is missing: a caller also needs a folder that cannot be read. */
function refusedWithSubfolder(vault: VaultSummary): boolean {
  return (
    keptInSubfolder(vault) && vault.git_error?.code === CHECKOUT_REFUSED_CODE
  );
}

/** Whether a Git Vault without its folder is waiting for its very first
 * download. A Vault whose repository is there without the folder, or whose
 * folder is there but cannot be opened, is not, whatever its Git status says
 * (#968). */
export function firstDownloadRunning(vault: VaultSummary): boolean {
  return (
    isDownloaded(vault) &&
    vault.git === "pending" &&
    vault.activation === "unavailable" &&
    vault.activation_error?.code !== "vault_path_unreadable" &&
    vault.activation_error?.detail?.kind !== "not_in_checkout"
  );
}

/** Why a Vault is not answering, in words that say what to do (#845), or the
 * server's own message where there are none for its code. The server sends
 * `vault_path_unavailable` as not retryable for one case only, a path holding
 * a null byte, which none of these sentences describes. */
function activationSentence(vault: VaultSummary): string | undefined {
  const error = vault.activation_error;
  if (error?.code !== "vault_path_unavailable" || !error.retryable) {
    return error?.message;
  }
  // The folder of a downloaded Vault is Hatchdoor's own, made by the first clone:
  // its path means nothing to the reader, and its absence means no clone yet.
  // Unless what is missing is the subfolder this Vault is kept in: the server
  // says the repository is there without it, whatever stopped the last sync
  // (#968), Git is healthy, so the repository did download, or a first
  // download was refused for it.
  if (isDownloaded(vault)) {
    if (firstDownloadRunning(vault)) {
      return "This Vault's notes are being downloaded from Git for the first time.";
    }
    if (
      error.detail?.kind === "not_in_checkout" ||
      refusedWithSubfolder(vault) ||
      (vault.git === "ready" && keptInSubfolder(vault))
    ) {
      return SUBFOLDER_MISSING;
    }
    if (vault.git === "ready") {
      return error.message;
    }
    return "This Vault's notes haven't been downloaded from Git yet. Check its Git address and sign-in, then press Try again.";
  }
  if (!vault.source) {
    return error.message;
  }
  const folder =
    vault.source.type === "existing_git" && vault.source.repository_path
      ? joinedPath(
          vault.source.repository_path,
          vault.source.vault_subdirectory,
        )
      : vault.source.type === "local"
        ? vault.source.path
        : undefined;
  if (!folder) {
    return "Hatchdoor can't find this Vault's folder. Ask an admin to check that it still exists, then press Try again.";
  }
  return `Hatchdoor can't find this Vault's folder: ${folder}. Check that it still exists and that the server can reach it, then press Try again.`;
}

// The Git status code for a checkout that does not match the Vault's settings.
// A first download is refused with it when the Vault's subfolder is not in the
// repository (`contained_vault_path` in `src/git/managed_checkout.rs`).
const CHECKOUT_REFUSED_CODE = "managed_git_validation_failed";

// The Git status codes the server sends for a sync halted on a merge conflict
// (ADR-30) and for one halted on files changed by hand where the sync cannot
// reconcile them (`src/git/managed_task.rs`).
const SYNC_CONFLICT_CODE = "managed_git_conflict";
const DIRTY_WORKING_COPY_CODE = "managed_git_dirty_working_copy";

/**
 * Each Vault's single trailing slot: its note count when healthy, a
 * shimmering placeholder while indexing, or one condition word otherwise —
 * never a count and a condition together (#116, amended by #117).
 *
 * Priority (worst first): `unavailable` outranks every Git condition, which
 * outranks `stale`, which outranks indexing. A Vault waiting its turn to
 * index behind another Vault (ADR-35) shows `waiting` in place of anything
 * below the Git conditions, unless it is ready or a failure rides along. A
 * searchable Vault whose own reindex is running keeps its count (#483): it
 * reports `stale` with no error, and search answers throughout. A Vault that has never
 * published a snapshot reports the same `search: "unavailable"` the API uses
 * for a vanished directory, but only the latter also turns `activation`
 * `"unavailable"` (`activation_snapshot` in `src/vault_runtime.rs`: a Vault
 * whose directory stats fine is `"active"` the moment it is enabled,
 * regardless of whether it has indexed yet). Checking `activation` first is
 * what tells "first index" apart from "lost it" without reopening the
 * frozen contract, exactly as #116's resolution describes.
 *
 * `demoMode` clamps every condition to the amber tier with an
 * instruction-free sentence (#152) — nobody browsing a public demo is the
 * one who would act on it.
 */
export function deriveVaultSlot(
  vault: VaultSummary,
  noteCount: number | undefined,
  demoMode = false,
): VaultSlotState {
  if (vault.activation === "unavailable") {
    return {
      kind: "condition",
      word: "unavailable",
      tier: slotTier(demoMode, "error"),
      sentence: slotSentence(
        demoMode,
        activationSentence(vault),
        "This Vault should be answering and is not.",
      ),
    };
  }
  if (vault.git === "unavailable") {
    if (vault.git_error?.code === SYNC_CONFLICT_CODE) {
      return {
        kind: "condition",
        word: "conflict",
        tier: slotTier(demoMode, "error"),
        sentence: slotSentence(
          demoMode,
          vault.git_error.message,
          "A content conflict is blocking Git sync for this Vault.",
        ),
      };
    }
    if (vault.git_error?.code === DIRTY_WORKING_COPY_CODE) {
      return {
        kind: "condition",
        word: "sync stopped",
        tier: slotTier(demoMode, "error"),
        sentence: slotSentence(
          demoMode,
          vault.git_error.message,
          "Files changed by hand in this Vault's repository halted Git sync.",
        ),
      };
    }
    return {
      kind: "condition",
      word: "sync failed",
      tier: "warn",
      sentence: slotSentence(
        demoMode,
        vault.git_error?.message,
        "The last Git sync for this Vault did not succeed.",
      ),
    };
  }
  // Waiting stands in wherever the Vault would otherwise show indexing:
  // building, browsable while search builds, or stale only because a rebuild
  // has not finished. A Vault that is ready already shows its count, and a
  // failure keeps its condition, so a routine reindex queued behind another
  // Vault changes nothing on screen.
  if (
    vault.index_turn === "waiting" &&
    vault.search !== "ready" &&
    !vault.search_error
  ) {
    return { kind: "waiting", sentence: waitingSentence(vault) };
  }
  // A searchable Vault whose own reindex is running answers search from its
  // previous index the whole time (#483). Nothing is wrong and nothing needs
  // doing, so it keeps its count, as a ready Vault waiting its turn does.
  if (
    vault.search === "stale" &&
    vault.index_turn === "running" &&
    !vault.search_error
  ) {
    return { kind: "count", count: noteCount ?? null };
  }
  if (vault.search === "stale") {
    return {
      kind: "condition",
      word: "stale",
      tier: "warn",
      sentence: slotSentence(
        demoMode,
        vault.search_error?.message,
        "The last index build for this Vault failed.",
      ),
    };
  }
  // Browsable outranks indexing: the Vault has published its notes and is
  // usable now, so it shows what it has rather than a placeholder. The
  // embedding pass that follows is reported alongside the count, not instead
  // of it.
  if (vault.search === "browsable") {
    // A browsable Vault carrying an error is one whose embedding pass failed
    // after its notes were published. It is still browsable, but "search is
    // still building" would be a lie — nothing is building until a retry.
    if (vault.search_error) {
      return {
        kind: "condition",
        word: "search failed",
        tier: slotTier(demoMode, "warn"),
        sentence: slotSentence(
          demoMode,
          vault.search_error.message,
          "This Vault can be browsed, but building its search failed.",
        ),
      };
    }
    return {
      kind: "count-pending-search",
      count: noteCount ?? null,
      sentence: "Browsing is ready. Search for this Vault is still building.",
    };
  }
  if (vault.search === "indexing" || vault.search === "unavailable") {
    return { kind: "indexing" };
  }
  return { kind: "count", count: noteCount ?? null };
}

// The two codes the server sends for a read of a Vault it cannot open: the
// first from the note routes, the second from the tree, graph, statistics and
// a retry that found the folder still missing.
const VAULT_UNAVAILABLE_CODES = new Set([
  "vault_read_unavailable",
  "vault_unavailable",
]);

// How the server opens its refusal of a read that could not walk the Vault's
// folder at all (`src/vault_runtime.rs`). One note that cannot be read has the
// same code and another message.
const WHOLE_FOLDER_UNREADABLE = "Could not read Vault ";

/** Whether a read failed because its Vault's folder is not there to read. A
 * sync that finds the subfolder gone from the repository reports that on `git`
 * alone and leaves the Vault `active`, so a note, which is read from the
 * folder itself, is refused while the listing says the Vault answers (#867). */
export function failedOnMissingFolder(
  failure: Pick<ReadFailure, "code" | "message">,
  vault: VaultSummary | undefined,
): vault is VaultSummary {
  return (
    VAULT_UNAVAILABLE_CODES.has(failure.code ?? "") &&
    vault !== undefined &&
    (vault.activation === "unavailable" ||
      (refusedWithSubfolder(vault) &&
        failure.message.startsWith(WHOLE_FOLDER_UNREADABLE)))
  );
}

/** The Vault a failed read is explained by: as it is `now`, or as it was
 * `then`, when the read failed, if it has come back since and is being read
 * again. */
export function vaultBehindFailure(
  now: VaultSummary | undefined,
  then: VaultSummary | undefined,
): VaultSummary | undefined {
  return now?.activation === "unavailable" ? now : (then ?? now);
}

/** Whether a read may have failed because the Vault's folder went away and
 * the server, which looks at it once a minute, has not noticed (#867). Never
 * for a folder Hatchdoor downloads itself: only a sync looks at that one. */
export function folderMayHaveGone(
  failure: Pick<ReadFailure, "code">,
  vault: VaultSummary | undefined,
): boolean {
  return (
    VAULT_UNAVAILABLE_CODES.has(failure.code ?? "") &&
    vault?.activation === "active" &&
    vault.source !== undefined &&
    vault.source.type !== "managed_git"
  );
}

/**
 * What a read of one Vault that failed says (#845). The server answers a read
 * of a Vault it cannot open by quoting the activation error inside a sentence
 * of its own, so the Vault's condition says it instead, in the same words as
 * its slot. A Vault still listed as active has no such slot, and gets the
 * sentence for a missing subfolder.
 */
export function readFailureSentence(
  failure: Pick<ReadFailure, "code" | "message">,
  vault: VaultSummary | undefined,
  demoMode = false,
): string {
  if (!failedOnMissingFolder(failure, vault)) {
    return failure.message;
  }
  if (vault.activation === "active") {
    return SUBFOLDER_MISSING;
  }
  const slot = deriveVaultSlot(vault, undefined, demoMode);
  return slot.kind === "condition" ? slot.sentence : failure.message;
}

function waitingSentence(vault: VaultSummary): string {
  if (vault.search === "browsable") {
    return "Browsing is ready. Search for this Vault waits its turn to index behind another Vault.";
  }
  if (vault.search === "stale") {
    return "Search answers from this Vault's previous index while it waits its turn to index behind another Vault.";
  }
  return "This Vault waits its turn to index behind another Vault.";
}

/**
 * The current scope's count-or-condition, in the same words §27's slot
 * renders, for the shell's polite live region (#146). `null` means not yet
 * known (an indexing Vault, or a count the stats read has not supplied) — the
 * live region must never announce a value it does not have.
 */
export function describeScopeSlot(
  scope: VaultScope,
  vaults: VaultSummary[],
  counts: Record<VaultId, number | undefined>,
  demoMode = false,
): string | null {
  if (scope === "all") {
    const aggregate = deriveVaultAggregate(vaults, counts, demoMode);
    if (aggregate.kind === "count") {
      return `${aggregate.count} Vault${aggregate.count === 1 ? "" : "s"}`;
    }
    return `${aggregate.participating} of ${aggregate.total} answering`;
  }
  const vault = vaults.find((candidate) => candidate.vault_id === scope);
  if (!vault) {
    return null;
  }
  const slot = deriveVaultSlot(vault, counts[vault.vault_id], demoMode);
  if (slot.kind === "indexing") {
    return null;
  }
  if (slot.kind === "condition") {
    return slot.word;
  }
  if (slot.kind === "waiting") {
    return "waiting";
  }
  if (slot.count === null) {
    return slot.kind === "count-pending-search"
      ? "Search still building"
      : null;
  }
  const notes = `${slot.count} note${slot.count === 1 ? "" : "s"}`;
  return slot.kind === "count-pending-search"
    ? `${notes}, search still building`
    : notes;
}

/**
 * The `All Vaults` row's and the collapsed Scope head's shared aggregate:
 * the enabled-Vault count when every Vault is healthy or indexing (both
 * "participating" — an indexing Vault keeps answering from its previous
 * snapshot), or the shortfall against the worst tier present when some are
 * not (#116, amended by #117).
 */
export function deriveVaultAggregate(
  vaults: VaultSummary[],
  counts: Record<VaultId, number | undefined>,
  demoMode = false,
): VaultAggregate {
  let worstTier: "warn" | "error" | null = null;
  let participating = 0;
  for (const vault of vaults) {
    const slot = deriveVaultSlot(vault, counts[vault.vault_id], demoMode);
    if (slot.kind === "condition") {
      worstTier = slot.tier === "error" ? "error" : (worstTier ?? "warn");
    } else {
      participating += 1;
    }
  }
  if (worstTier === null) {
    return { kind: "count", count: vaults.length };
  }
  return {
    kind: "shortfall",
    participating,
    total: vaults.length,
    tier: worstTier,
  };
}

/** Whether the note at `relativePath` (Vault-relative and without `.md`, as
 * note reads report it) is one of the files the Vault's current sync conflict
 * lists (ADR-30). The conflict names repository-relative file paths, so the
 * note's path gets its extension back and, for a Vault kept in a folder of
 * its repository, that folder in front. A conflict listing more files than it
 * names can only match the ones it names. */
export function noteInSyncConflict(
  vault: VaultSummary | undefined,
  relativePath: string | undefined,
): boolean {
  if (!vault || !relativePath) return false;
  const error = vault.git_error;
  if (error?.code !== SYNC_CONFLICT_CODE) return false;
  if (error.detail?.kind !== "affected_paths") return false;
  const subdirectory =
    vault.source?.type === "local"
      ? undefined
      : vault.source?.vault_subdirectory?.replace(/^\/+|\/+$/g, "");
  const file = `${relativePath}.md`;
  const repositoryPath = subdirectory ? `${subdirectory}/${file}` : file;
  return error.detail.paths.includes(repositoryPath);
}
