import { useId, useRef, useState } from "react";

import { HiddenInDemo, SwitchedOffInput } from "../../components/HiddenInDemo";
import { isDemoRefusal } from "../../lib/nothingChanges";
import { useIsVisitor } from "../../lib/visiting";
import { joinNames, RefusedOnADemo, type HomeFolders } from "../signing-in";
import { FolderPicker } from "./FolderPicker";
import { NoHomeFolders } from "./NoHomeFolders";
import { SettingsModal } from "./SettingsModal";
import type { GitBehavior } from "./vaultGitBehavior";
import {
  behaviorOptions,
  buildSourceForBehavior,
  clampPollMinutes,
  DEFAULT_POLL_MINUTES,
  fetchRegistryRevision,
  isRemoteBacked,
  MAX_POLL_MINUTES,
  MIN_POLL_MINUTES,
  parseExcludePatterns,
  withIdentityFields,
} from "./vaultGitBehavior";
import type { CreateVaultKind } from "./vaultCreation";
import {
  createVault,
  folderSource,
  gitAddressSource,
  validateCreateSource,
} from "./vaultCreation";
import type { VaultSummary } from "../../types";

const KIND_LABEL: Record<CreateVaultKind, string> = {
  empty: "A new empty Vault",
  git: "A Git address",
  folder: "A folder on this server",
};

const NOBODY_ELSE = "Only you can open it until you share it.";

/** The one creation flow every `Add a Vault` entry point opens (issue #153):
 * the settings index (#148) and the zero-Vault workspace state (#150) both
 * render their own button, but neither owned wiring it to a real flow — this
 * is that flow, mounted once per open by its callers rather than kept alive
 * hidden, so its form state always starts fresh.
 *
 * What it adds goes into the home folder of whoever adds it (ADR-60). Only an
 * admin connects a folder that is already on the server. */
export function VaultCreationDialog({
  onClose,
  onCreated,
  isAdmin,
  homeFolders,
  otherAdmins,
}: {
  onClose: () => void;
  onCreated: (vault: VaultSummary) => void;
  isAdmin: boolean;
  homeFolders: HomeFolders;
  /** Whom to ask while there is no place for home folders. */
  otherAdmins: string[];
}) {
  const isVisitor = useIsVisitor();
  const hasHomes = homeFolders.ready;
  const helpId = useId();
  const [name, setName] = useState("");
  const [excludeDraft, setExcludeDraft] = useState("");
  const [kind, setKind] = useState<CreateVaultKind>(
    hasHomes ? "empty" : "folder",
  );
  const [pathDraft, setPathDraft] = useState("");
  // A folder is picked from the list (#430) unless the reader asks to type
  // a path, for a folder mounted somewhere the list does not cover.
  const [pathMode, setPathMode] = useState<"pick" | "type">("pick");
  const [behavior, setBehavior] = useState<GitBehavior>("no_git");
  const [repoUrlDraft, setRepoUrlDraft] = useState("");
  const [branchDraft, setBranchDraft] = useState("");
  const [subdirDraft, setSubdirDraft] = useState("");
  const [pollMinutesDraft, setPollMinutesDraft] = useState(
    String(DEFAULT_POLL_MINUTES),
  );
  const [signIn, setSignIn] = useState<"none" | "token">("none");
  const [credToken, setCredToken] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [isRefusedOnADemo, setIsRefusedOnADemo] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  // A ref rather than the `submitting` state alone: two click events fired
  // before React commits the state update from the first (a double-click or
  // double-tap) must not both pass this guard, and only a synchronous read
  // is safe against that race.
  const submittingRef = useRef(false);

  const baseSource = folderSource(pathDraft);
  const behaviorOpts = behaviorOptions(baseSource);
  const remoteBacked = isRemoteBacked(behavior);
  const connectedFolder = withIdentityFields(
    buildSourceForBehavior(baseSource, behavior),
    {
      repositoryUrl: repoUrlDraft,
      branch: branchDraft,
      subdirectory: subdirDraft,
      pollMinutes: clampPollMinutes(pollMinutesDraft),
    },
  );

  // The remote fields (repository URL, branch, subdirectory, schedule,
  // sign-in) only mean anything once the chosen behaviour actually talks to
  // a remote — clearing them whenever a switch leaves that state keeps a
  // value typed for an earlier, abandoned choice from lingering invisibly
  // and reappearing pre-filled (or, for sign-in, being sent against a source
  // the server would refuse to accept it on at all) if the user switches
  // back later.
  const resetRemoteFields = () => {
    setRepoUrlDraft("");
    setBranchDraft("");
    setSubdirDraft("");
    setPollMinutesDraft(String(DEFAULT_POLL_MINUTES));
    setSignIn("none");
    setCredToken("");
  };

  const selectKind = (next: CreateVaultKind) => {
    setKind(next);
    setBehavior("no_git");
    resetRemoteFields();
  };

  const selectBehavior = (next: GitBehavior) => {
    setBehavior(next);
    if (!isRemoteBacked(next)) resetRemoteFields();
  };

  const problemWithSource = (): string | null => {
    if (kind === "empty") return null;
    if (kind === "git")
      return repoUrlDraft.trim()
        ? null
        : "Enter the address of the repository.";
    if (pathMode === "pick" && !pathDraft.trim())
      return "Pick the folder that holds your notes, or type its path.";
    return (
      validateCreateSource(connectedFolder) ??
      (remoteBacked && signIn === "token" && !credToken.trim()
        ? "Enter an access token, or choose No sign-in."
        : null)
    );
  };

  const handleSubmit = async () => {
    if (submittingRef.current) return;
    setError(null);
    const trimmedName = name.trim();
    if (!trimmedName) {
      setError("Enter a name for this Vault.");
      return;
    }
    const problem = problemWithSource();
    // A demo hides the folders, so a visitor cannot pick one.
    if (problem && !(isVisitor && kind === "folder")) {
      setError(problem);
      return;
    }
    submittingRef.current = true;
    setSubmitting(true);
    const revision = await fetchRegistryRevision();
    if (revision === null) {
      setError(
        "Could not reach the server. Check the connection and try again.",
      );
      submittingRef.current = false;
      setSubmitting(false);
      return;
    }
    const token = credToken.trim();
    const result = await createVault({
      expectedRegistryRevision: revision,
      name: trimmedName,
      source:
        kind === "empty"
          ? { type: "new_folder" }
          : kind === "git"
            ? gitAddressSource(repoUrlDraft)
            : connectedFolder,
      excludePatterns:
        kind === "folder" ? parseExcludePatterns(excludeDraft) : [],
      credentials: token ? { token } : undefined,
    });
    submittingRef.current = false;
    setSubmitting(false);
    if (!result.ok) {
      if (isDemoRefusal(result)) {
        setError(null);
        setIsRefusedOnADemo(true);
        return;
      }
      setError(
        result.code === "registry_revision_conflict"
          ? "This changed elsewhere just now. Try again."
          : (result.message ?? "This Vault could not be created."),
      );
      return;
    }
    onCreated(result.vault);
  };

  if (!hasHomes && !isAdmin) {
    return (
      <SettingsModal label="Add a Vault" onClose={onClose}>
        <h3>Add a Vault</h3>
        <p>
          This server has no place for Vaults of your own yet. An admin can set
          that up: ask {joinNames(otherAdmins)}.
        </p>
        <div className="settings-modal-actions">
          <button type="button" className="settings-btn" onClick={onClose}>
            Close
          </button>
        </div>
      </SettingsModal>
    );
  }

  const kinds: CreateVaultKind[] = isAdmin
    ? ["empty", "git", "folder"]
    : ["empty", "git"];
  // A Vault downloaded from Git has the state folder to go to.
  const lacksHome = kind === "empty" && !hasHomes;

  return (
    <SettingsModal
      label="Add a Vault"
      className="settings-modal-form"
      onClose={onClose}
      closeDisabled={submitting}
    >
      <h3>Add a Vault</h3>

      <label className="settings-field">
        <span className="settings-row-label">Name</span>
        <input
          className="settings-input"
          aria-label="Vault name"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </label>

      <div className="settings-field">
        <span className="settings-row-label">Start from</span>
        <div
          className="settings-segmented settings-segmented-stackable"
          role="group"
          aria-label="Start from"
        >
          {kinds.map((item) => (
            <button
              key={item}
              type="button"
              aria-pressed={kind === item}
              onClick={() => selectKind(item)}
            >
              {KIND_LABEL[item]}
            </button>
          ))}
        </div>
      </div>

      {kind === "git" ? (
        <>
          <label className="settings-field">
            <span className="settings-row-label">Repository URL</span>
            <span className="settings-row-help" id={`${helpId}-url`}>
              Hatchdoor downloads the notes from here.
            </span>
            <input
              className="settings-input"
              aria-label="Repository URL"
              aria-describedby={`${helpId}-url`}
              value={repoUrlDraft}
              onChange={(event) => setRepoUrlDraft(event.target.value)}
            />
          </label>
          <label className="settings-field">
            <span className="settings-row-label">Access token (optional)</span>
            <span className="settings-row-help" id={`${helpId}-token`}>
              For a repository that needs a sign-in.
            </span>
            {isVisitor ? (
              <SwitchedOffInput label="Access token (optional)" />
            ) : (
              <input
                className="settings-input"
                type="password"
                autoComplete="off"
                aria-label="Access token (optional)"
                aria-describedby={`${helpId}-token`}
                value={credToken}
                onChange={(event) => setCredToken(event.target.value)}
              />
            )}
          </label>
        </>
      ) : null}

      {kind === "folder" ? null : lacksHome ? (
        <>
          <p>This server has no place for home folders yet.</p>
          <NoHomeFolders homeFolders={homeFolders} />
        </>
      ) : (
        <p className="settings-row-help">
          {hasHomes
            ? "It is kept in your own folder on the server."
            : "It is kept in Hatchdoor's state folder, because this server has no place for home folders yet."}{" "}
          {NOBODY_ELSE}
        </p>
      )}

      {kind === "folder" && pathMode === "pick" ? (
        <div className="folder-picker-field">
          <span>
            <span className="settings-row-label">Folder</span>
            <span className="settings-row-help">
              The folders Hatchdoor can see, with how many notes each holds.
            </span>
          </span>
          {isVisitor ? (
            <span>
              <HiddenInDemo />
            </span>
          ) : (
            <>
              <FolderPicker value={pathDraft} onPick={setPathDraft} />
              <button
                type="button"
                className="folder-picker-more"
                onClick={() => setPathMode("type")}
              >
                Type a path instead
              </button>
            </>
          )}
        </div>
      ) : null}

      {kind === "folder" && pathMode === "type" ? (
        <div className="folder-picker-field">
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Folder path</span>
              <span className="settings-row-help">
                A folder already on this server.
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Folder path"
              value={pathDraft}
              onChange={(event) => setPathDraft(event.target.value)}
            />
          </label>
          <button
            type="button"
            className="folder-picker-more"
            onClick={() => setPathMode("pick")}
          >
            Pick from the list instead
          </button>
        </div>
      ) : null}

      {kind === "folder" ? (
        <>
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
              value={excludeDraft}
              onChange={(event) => setExcludeDraft(event.target.value)}
            />
          </label>

          <div className="settings-row">
            <span>
              <span className="settings-row-label">Git behaviour</span>
            </span>
            <div
              className="settings-segmented"
              role="group"
              aria-label="Git behaviour"
            >
              {behaviorOpts.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  aria-pressed={behavior === item.id}
                  onClick={() => selectBehavior(item.id)}
                >
                  {item.label}
                </button>
              ))}
            </div>
          </div>
        </>
      ) : null}

      {remoteBacked ? (
        <>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Repository URL</span>
            </span>
            <input
              className="settings-input"
              aria-label="Repository URL"
              value={repoUrlDraft}
              onChange={(event) => setRepoUrlDraft(event.target.value)}
            />
          </label>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">Branch (optional)</span>
            </span>
            <input
              className="settings-input"
              aria-label="Branch"
              value={branchDraft}
              onChange={(event) => setBranchDraft(event.target.value)}
            />
          </label>
          <label className="settings-row">
            <span>
              <span className="settings-row-label">
                Folder within the repository (optional)
              </span>
            </span>
            <input
              className="settings-input"
              aria-label="Folder within the repository"
              value={subdirDraft}
              onChange={(event) => setSubdirDraft(event.target.value)}
            />
          </label>
          <div className="settings-row">
            <span>
              <span className="settings-row-label">Sign-in</span>
            </span>
            <div className="settings-choice-stack">
              <div
                className="settings-segmented"
                role="group"
                aria-label="Sign-in"
              >
                <button
                  type="button"
                  aria-pressed={signIn === "none"}
                  onClick={() => {
                    setSignIn("none");
                    setCredToken("");
                  }}
                >
                  No sign-in
                </button>
                <button
                  type="button"
                  aria-pressed={signIn === "token"}
                  onClick={() => setSignIn("token")}
                >
                  Access token
                </button>
              </div>
              {signIn === "token" && isVisitor ? (
                <SwitchedOffInput label="Repository access token" />
              ) : signIn === "token" ? (
                <input
                  className="settings-input"
                  type="password"
                  aria-label="Repository access token"
                  value={credToken}
                  onChange={(event) => setCredToken(event.target.value)}
                />
              ) : null}
            </div>
          </div>
          <div className="settings-row">
            <span>
              <span className="settings-row-label">Sync schedule</span>
              <span className="settings-row-help">
                Hatchdoor has no way to be told when something is pushed, so it
                checks on this schedule.
              </span>
            </span>
            <div className="settings-inline">
              <input
                className="settings-input settings-input-short"
                type="number"
                min={MIN_POLL_MINUTES}
                max={MAX_POLL_MINUTES}
                aria-label="Sync schedule in minutes"
                value={pollMinutesDraft}
                onChange={(event) => setPollMinutesDraft(event.target.value)}
              />
              <span className="settings-unit">minutes</span>
            </div>
          </div>
        </>
      ) : null}

      {error ? (
        <div className="settings-notice settings-notice-err" role="alert">
          {error}
        </div>
      ) : null}

      {isRefusedOnADemo ? (
        <RefusedOnADemo onClose={onClose} />
      ) : (
        <div className="settings-modal-actions">
          <button
            type="button"
            className="settings-btn"
            onClick={onClose}
            disabled={submitting}
          >
            Cancel
          </button>
          <button
            type="button"
            className="settings-btn settings-btn-hot"
            onClick={() => void handleSubmit()}
            disabled={submitting || lacksHome}
          >
            {submitting ? "Creating…" : "Create Vault"}
          </button>
        </div>
      )}
    </SettingsModal>
  );
}
