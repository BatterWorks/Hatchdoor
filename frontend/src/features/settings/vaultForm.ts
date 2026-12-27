/**
 * What a Vault's settings page has in its fields, and whether that differs
 * from what the server holds (#854). Fields compare the way they are saved,
 * so a stray space or separator the server would drop is not a change. The
 * rules mirror the `normalize_*` functions in `src/vault_registry.rs`.
 */

import type { VaultSource, VaultSummary } from "../../types";
import {
  behaviorOf,
  buildSourceForBehavior,
  clampPollMinutes,
  DEFAULT_POLL_MINUTES,
  type GitBehavior,
  gitSource,
  isRemoteBacked,
  MIN_POLL_MINUTES,
  normalizeSubdirectory,
  parseExcludePatterns,
  withIdentityFields,
} from "./vaultGitBehavior";

export type VaultForm = {
  name: string;
  exclude: string;
  archive: string;
  identityName: string;
  identityEmail: string;
  /** `null` for a Vault whose source the server did not send. */
  behavior: GitBehavior | null;
  repositoryUrl: string;
  branch: string;
  subdirectory: string;
  pollMinutes: string;
  signIn: "none" | "token";
  /** Always empty until typed: the saved token never reaches the page. */
  token: string;
};

type Field = keyof VaultForm;

const GIT_FIELDS: readonly Field[] = [
  "behavior",
  "repositoryUrl",
  "branch",
  "subdirectory",
  "pollMinutes",
  "signIn",
  "token",
];

/** The fields as they stand with nothing edited. */
export function formFromVault(vault: VaultSummary): VaultForm {
  const git = gitSource(vault.source);
  return {
    name: vault.name,
    exclude: vault.exclude_patterns.join(", "),
    archive: vault.archive_folder ?? "",
    identityName: vault.commit_identity?.name ?? "",
    identityEmail: vault.commit_identity?.email ?? "",
    behavior: vault.source ? behaviorOf(vault.source) : null,
    repositoryUrl: git?.repository_url ?? "",
    branch: git?.branch ?? "",
    subdirectory: git?.vault_subdirectory ?? "",
    pollMinutes: String(
      git
        ? Math.max(MIN_POLL_MINUTES, Math.round(git.poll_interval_secs / 60))
        : DEFAULT_POLL_MINUTES,
    ),
    signIn: vault.credential_configured ? "token" : "none",
    token: "",
  };
}

/** The fields after choosing a Git behaviour. Whenever they come on or go off
 * the screen they go back to their saved values: a token typed for a remote
 * behaviour must not ride along, unseen, on a save the server refuses for it
 * (#338), and what comes back is what the Vault holds now, even when it was
 * changed elsewhere in between (#880). */
export function withBehavior(
  vault: VaultSummary,
  form: VaultForm,
  behavior: GitBehavior,
): VaultForm {
  if (isRemoteBacked(behavior) && isRemoteBacked(form.behavior))
    return { ...form, behavior };
  const saved = formFromVault(vault);
  const git = Object.fromEntries(GIT_FIELDS.map((key) => [key, saved[key]]));
  return { ...form, ...(git as Partial<VaultForm>), behavior };
}

/** The schedule field as a save would leave it. The page shows whole minutes,
 * and an interval set outside it can be longer than it allows: left as it was
 * shown, it is not a change. */
function pollMinutesAsSaved(typed: string, shown: string): string {
  return typed === shown ? shown : String(clampPollMinutes(typed));
}

/** The source a save would send for these fields. */
export function sourceFromForm(
  vault: VaultSummary,
  form: VaultForm,
): VaultSource | undefined {
  if (!vault.source || !form.behavior) return vault.source;
  const shown = formFromVault(vault).pollMinutes;
  const pollMinutes = pollMinutesAsSaved(form.pollMinutes, shown);
  return withIdentityFields(
    buildSourceForBehavior(vault.source, form.behavior),
    {
      repositoryUrl: form.repositoryUrl,
      branch: form.branch,
      subdirectory: form.subdirectory,
      pollMinutes: pollMinutes === shown ? null : Number(pollMinutes),
    },
  );
}

type CredentialsPatch =
  | { action: "keep" }
  | { action: "remove" }
  | { action: "replace"; token: string };

export function credentialsPatch(form: VaultForm): CredentialsPatch {
  // Sign-in is not on screen for a behaviour without a remote, and the
  // registry drops a credential on such a source anyway.
  if (!isRemoteBacked(form.behavior)) return { action: "remove" };
  if (form.signIn === "none") return { action: "remove" };
  const token = form.token.trim();
  return token ? { action: "replace", token } : { action: "keep" };
}

/** `form` as a save would leave it, beside the untouched `base`. */
function asSaved(form: VaultForm, base: VaultForm): VaultForm {
  // What is left blank or slashes alone is refused, not saved as empty, so it
  // stays a change and the server can say why.
  const archive = form.archive.trim().replace(/^\/+|\/+$/g, "");
  return {
    ...form,
    name: form.name.trim(),
    exclude: parseExcludePatterns(form.exclude).join(","),
    archive: archive || form.archive,
    identityName: form.identityName.trim() || form.identityName,
    identityEmail: form.identityEmail.trim() || form.identityEmail,
    repositoryUrl: form.repositoryUrl.trim(),
    branch: form.branch.trim(),
    subdirectory: normalizeSubdirectory(form.subdirectory),
    pollMinutes: pollMinutesAsSaved(form.pollMinutes, base.pollMinutes),
    token: form.token.trim(),
  };
}

/** The fields a save would change on the server. */
function changedFields(vault: VaultSummary, form: VaultForm): Field[] {
  const base = formFromVault(vault);
  const saved = asSaved(form, base);
  const before = asSaved(base, base);
  return (Object.keys(form) as Field[]).filter((field) => {
    if (saved[field] === before[field]) return false;
    // A save sends none of these for a behaviour without a remote.
    if (field !== "behavior" && GIT_FIELDS.includes(field))
      if (!isRemoteBacked(form.behavior)) return false;
    // An access token chosen but not typed saves nothing.
    return !(
      field === "signIn" &&
      form.signIn === "token" &&
      saved.token === ""
    );
  });
}

/** Whether saving this form would change anything the server holds. */
export function hasUnsavedChanges(
  vault: VaultSummary,
  form: VaultForm,
): boolean {
  return changedFields(vault, form).length > 0;
}

/** Carries the form over to a newer record of the same Vault: a field being
 * edited keeps what was typed, every other one follows the server. Without
 * this, a rename made elsewhere would read as an edit made here. */
export function followVault(
  form: VaultForm,
  previous: VaultSummary,
  next: VaultSummary,
): VaultForm {
  const base = formFromVault(previous);
  const target = formFromVault(next);
  const changed = changedFields(previous, form);
  // Git edits have nowhere to go once the Vault lost its remote elsewhere, so
  // the whole group stays as the reader left it.
  const keepGit =
    !isRemoteBacked(target.behavior) &&
    changed.some((field) => GIT_FIELDS.includes(field));
  const kept = Object.entries(form).filter(([key]) => {
    const field = key as Field;
    return (
      target[field] === base[field] ||
      changed.includes(field) ||
      (keepGit && GIT_FIELDS.includes(field)) ||
      (field === "signIn" && changed.includes("token"))
    );
  });
  return { ...target, ...(Object.fromEntries(kept) as Partial<VaultForm>) };
}
