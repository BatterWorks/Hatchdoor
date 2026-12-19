#!/usr/bin/env node

// `just release-prepare <version>`: the first of the two release commands
// (ADR-36, ADR-37). It opens pull requests and a draft release, and stops. It
// never merges anything, never pushes to `development` or `main`, and never
// records the documentation review on anyone's behalf.
//
// The first run cuts `docs/release-v<version>` off `development`, sets the
// version in the four version files and the README's version example, dates
// the changelog's Unreleased section, drafts the release's What's new
// highlights from it, runs the mechanical checks, and opens the version-bump pull request into
// `development`, carrying the judgment checklist, beside a draft
// GitHub Release made from the changelog section. The review happens on that
// pull request, so a fix it needs is committed to the bump branch; a run while
// the pull request is open runs the checks that commit needs, judged against
// the last commit the full suite passed on, and pushes it. Once the bump has
// merged, the next run opens the `development` to `main` release pull
// request, which carries no checklist.
//
// Every run works out where the release stands from git and GitHub rather
// than from local notes, so re-running after any step, or after a crash,
// resumes at the first step not yet done instead of repeating one.

import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  DOCS_ONLY,
  FULL,
  MANUAL_MODE,
  branchChanges,
  classify,
} from "./check-mode.mjs";
import {
  MAX_HIGHLIGHTS,
  MIN_HIGHLIGHTS,
  README,
  VERSION_FILES,
  WHATS_NEW_PAGE,
  addWhatsNewSection,
  compareVersions,
  draftHighlights,
  hasEntries,
  highlightProblems,
  latestReleaseVersion,
  parseVersion,
  readmeVersionProblems,
  releaseHeadingPrefix,
  releaseNotes,
  releaseSection,
  renameUnreleased,
  renderChecklist,
  setReadmeVersion,
  setVersions,
  undefinedReferences,
  unreleasedSection,
  versionDisagreements,
  whatsNewSection,
} from "./release-common.mjs";

const repositoryRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);

const REMOTE = "origin";
const DEVELOPMENT = "development";
const MAIN = "main";

class Refusal extends Error {}

function refuse(check, detail) {
  throw new Refusal(`release-prepare refused (${check}): ${detail}`);
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: repositoryRoot,
    encoding: "utf8",
    ...options,
  });
  if (result.error) {
    throw result.error;
  }
  return result;
}

function checked(command, args) {
  const result = run(command, args);
  if (result.status !== 0) {
    throw new Error(
      `${command} ${args.join(" ")} failed: ${result.stderr.trim() || result.stdout.trim() || `exit ${result.status}`}`,
    );
  }
  return result.stdout.trim();
}

const git = (...args) => checked("git", args);
const gh = (...args) => checked("gh", args);

function refExists(ref) {
  return run("git", ["rev-parse", "--verify", "--quiet", ref]).status === 0;
}

function remoteBranch(branch) {
  return `refs/remotes/${REMOTE}/${branch}`;
}

function developmentChangelog() {
  return git("show", `${REMOTE}/${DEVELOPMENT}:CHANGELOG.md`);
}

function today() {
  const now = new Date();
  const pad = (value) => String(value).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

async function readRepositoryFile(file) {
  return readFile(path.join(repositoryRoot, file), "utf8");
}

// The What's new page, or a refusal when it is missing: the bump drafts the
// release's highlights into it (ADR-42).
async function readWhatsNew() {
  try {
    return await readRepositoryFile(WHATS_NEW_PAGE);
  } catch (error) {
    if (error.code === "ENOENT") {
      refuse("highlights", `${WHATS_NEW_PAGE} is missing.`);
    }
    throw error;
  }
}

async function readVersionFiles() {
  const files = {};
  for (const file of VERSION_FILES) {
    files[file] = await readRepositoryFile(file);
  }
  return files;
}

// ---------------------------------------------------------------------------
// Step 1: refuse before touching anything

function requireCleanTree() {
  const status = git("status", "--porcelain", "--untracked-files=all");
  if (status !== "") {
    refuse(
      "clean working tree",
      `commit, stash or remove these first:\n${status}`,
    );
  }
}

function requireNewVersion(version) {
  const tags = git("tag", "--list", "v*").split("\n").filter(Boolean);
  const latest = latestReleaseVersion(tags);
  if (latest !== null && compareVersions(version, latest) <= 0) {
    refuse(
      "version",
      `${version} is not higher than the latest release tag, v${latest}.`,
    );
  }
}

function requireUnreleasedEntries() {
  const section = unreleasedSection(developmentChangelog());
  if (!section || !hasEntries(section.body)) {
    refuse(
      "changelog",
      `"## Unreleased" in CHANGELOG.md on ${DEVELOPMENT} has no entries, so there is nothing to release.`,
    );
  }
}

// ---------------------------------------------------------------------------
// Where the release stands on GitHub

function existingRelease(tag) {
  const result = run("gh", ["release", "view", tag, "--json", "isDraft,url"]);
  if (result.status === 0) {
    return JSON.parse(result.stdout);
  }
  if (/release not found/i.test(result.stderr)) {
    return null;
  }
  throw new Error(`gh release view ${tag} failed: ${result.stderr.trim()}`);
}

// A merged pull request wins over an open one, and an open one over a closed
// one, so a branch reused after a rejected attempt still resolves.
function bumpPullRequest(branch) {
  const pulls = JSON.parse(
    gh(
      "pr",
      "list",
      "--head",
      branch,
      "--base",
      DEVELOPMENT,
      "--state",
      "all",
      "--json",
      "number,url,state",
    ),
  );
  for (const state of ["MERGED", "OPEN", "CLOSED"]) {
    const pull = pulls.find((candidate) => candidate.state === state);
    if (pull) {
      return pull;
    }
  }
  return null;
}

// GitHub allows one open pull request per head and base, so an open one made
// for another version would block this release rather than stand in for it.
function openReleasePullRequest(version) {
  const pulls = JSON.parse(
    gh(
      "pr",
      "list",
      "--head",
      DEVELOPMENT,
      "--base",
      MAIN,
      "--state",
      "open",
      "--json",
      "number,url,title",
    ),
  );
  const pull = pulls[0] ?? null;
  if (pull && pull.title !== `Release v${version}`) {
    refuse(
      "release pull request",
      `${pull.url} is already open from ${DEVELOPMENT} into ${MAIN} as "${pull.title}", not "Release v${version}". Close it or finish that release first.`,
    );
  }
  return pull;
}

// ---------------------------------------------------------------------------
// Steps 2 to 4: the version-bump pull request

function switchToBumpBranch(branch) {
  if (refExists(`refs/heads/${branch}`)) {
    git("switch", branch);
    console.log(`Resuming on ${branch}.`);
    return;
  }
  if (refExists(remoteBranch(branch))) {
    git("switch", "--create", branch, "--track", `${REMOTE}/${branch}`);
    console.log(`Resuming on ${branch}, checked out from ${REMOTE}.`);
    return;
  }
  requireUnreleasedEntries();
  git("switch", "--create", branch, "--no-track", `${REMOTE}/${DEVELOPMENT}`);
  console.log(`Cut ${branch} from ${REMOTE}/${DEVELOPMENT}.`);
}

// The bump is made once. When the branch already has the dated section, the
// bump commit exists and nothing is rewritten: a version file edited after it
// is for checkBump to judge, not for this to overwrite. The tree was clean
// when the run started, so a crash before the commit leaves edits that the
// clean-tree check refuses on the next run.
async function applyBump(version) {
  const changelog = await readRepositoryFile("CHANGELOG.md");
  if (releaseSection(changelog, version)) {
    return;
  }
  const unreleased = unreleasedSection(changelog);
  if (!unreleased) {
    refuse(
      "changelog",
      `CHANGELOG.md has neither "## Unreleased" nor a "${releaseHeadingPrefix(version)}" section.`,
    );
  }

  const files = await readVersionFiles();
  let bumped;
  try {
    bumped = setVersions(files, version);
  } catch (error) {
    refuse("version files", error.message);
  }
  for (const file of VERSION_FILES) {
    if (bumped[file] !== files[file]) {
      await writeFile(path.join(repositoryRoot, file), bumped[file]);
    }
  }
  const readme = await readRepositoryFile(README);
  const bumpedReadme = setReadmeVersion(readme, version);
  if (bumpedReadme !== readme) {
    await writeFile(path.join(repositoryRoot, README), bumpedReadme);
  }
  const date = today();
  await writeFile(
    path.join(repositoryRoot, "CHANGELOG.md"),
    renameUnreleased(changelog, version, date),
  );
  // A section already written for this version, by hand before the bump, is
  // kept as it is.
  const whatsNew = await readWhatsNew();
  if (!whatsNewSection(whatsNew, version)) {
    await writeFile(
      path.join(repositoryRoot, WHATS_NEW_PAGE),
      addWhatsNewSection(
        whatsNew,
        version,
        date,
        draftHighlights(unreleased.body),
      ),
    );
  }

  if (git("status", "--porcelain") === "") {
    return;
  }
  git("add", "--", ...VERSION_FILES, README, "CHANGELOG.md", WHATS_NEW_PAGE);
  git(
    "commit",
    "--quiet",
    "-m",
    `docs: prepare the v${version} release`,
    "-m",
    `Sets the version to ${version} in ${VERSION_FILES.join(", ")} and the version example in ${README}, dates the changelog's Unreleased section as v${version}, and drafts the release's highlights in ${WHATS_NEW_PAGE}. Made by \`just release-prepare ${version}\`.`,
  );
  console.log(`Committed the version bump to ${version}.`);
}

// Which checks the branch's tip needs (#821). The full suite runs once; after
// it has passed, a later commit is judged by what it changed since the commit
// that passed. The comparison is always with the last full pass, never with a
// narrower one, so a manual edit keeps its tests until the suite passes again.

const NOTHING = "nothing";

// The last full pass for this version's bump branch, kept under the git
// directory beside the step markers of release-publish: local to this clone,
// never committed. It holds the commit and the Rust compiler the suite ran
// with. Rust is not pinned, and the release checklist updates it, so a pass
// with another compiler says nothing about the one the image will use.
function fullPassMarker(version) {
  return path.resolve(
    repositoryRoot,
    git(
      "rev-parse",
      "--git-path",
      `hatchdoor-release/v${version}/suite-passed`,
    ),
  );
}

function rustVersion() {
  // Not `run`, which throws when the program is missing.
  const result = spawnSync("rustc", ["--version"], {
    cwd: repositoryRoot,
    encoding: "utf8",
  });
  return result.status === 0 ? result.stdout.trim() : null;
}

function readFullPass(version) {
  try {
    const { commit, rust } = JSON.parse(
      readFileSync(fullPassMarker(version), "utf8"),
    );
    return /^[0-9a-f]{40,64}$/.test(commit) && typeof rust === "string"
      ? { commit, rust }
      : null;
  } catch {
    return null;
  }
}

function recordFullPass(version, commit, rust) {
  if (rust === null || git("status", "--porcelain") !== "") {
    console.log(
      "This pass is not remembered: the Rust version is unknown, or files changed while the checks ran.",
    );
    return;
  }
  const marker = fullPassMarker(version);
  mkdirSync(path.dirname(marker), { recursive: true });
  writeFileSync(marker, `${JSON.stringify({ commit, rust })}\n`);
}

// `.env.example` is text neither the build nor `check-full` reads; only
// `just smoke-install`, a checklist item of its own, uses it. It counts here
// and not in check-mode.mjs, whose list also decides what `just check` runs.
function isReleaseText({ file, status }) {
  return file === ".env.example" && status === "M";
}

function planChecks(version, rust) {
  const pass = readFullPass(version);
  if (pass === null) {
    return {
      mode: FULL,
      reason: "this clone holds no record of a full pass on this branch",
    };
  }
  const since = pass.commit.slice(0, 12);
  if (
    run("git", ["merge-base", "--is-ancestor", pass.commit, "HEAD"]).status !==
    0
  ) {
    return {
      mode: FULL,
      reason: `the full suite last passed on ${since}, which is not part of this branch`,
    };
  }
  if (pass.rust !== rust) {
    return {
      mode: FULL,
      reason: `the full suite passed on ${since} with ${pass.rust}, and this machine now has ${rust ?? "no working rustc"}`,
    };
  }
  const changes = branchChanges(repositoryRoot, pass.commit);
  if (changes.length === 0) {
    return {
      mode: NOTHING,
      reason: `the full suite passed on ${since} and no file changed since`,
    };
  }
  const judged = changes.filter((change) => !isReleaseText(change));
  const { mode, reason } =
    judged.length === 0 ? { mode: DOCS_ONLY } : classify(judged);
  const files = changes.map(({ file }) => file).join(", ");
  return {
    mode,
    reason:
      mode === DOCS_ONLY
        ? `since the full suite passed on ${since}, only text the build and the tests do not read changed: ${files}`
        : `since the full suite passed on ${since}, ${reason}`,
  };
}

const RECIPES = {
  [NOTHING]: { recipes: [], what: "Nothing to run." },
  [DOCS_ONLY]: {
    recipes: ["_check-scripts"],
    what: "Running the script checks alone, which take seconds.",
  },
  [MANUAL_MODE]: {
    recipes: ["_check-scripts", "_check-manual"],
    what: "Running the script checks and the tests that read the manual.",
  },
  [FULL]: {
    recipes: ["check-full"],
    what: "Running `just check-full`: every backend test in both feature configurations, the model tests and the frontend checks. A cold build takes tens of minutes; its output follows.",
  },
};

function runChecks(version, branch) {
  const commit = git("rev-parse", "HEAD");
  const rust = rustVersion();
  const { mode, reason } = planChecks(version, rust);
  const { recipes, what } = RECIPES[mode];
  console.log(`\nChecks for ${commit.slice(0, 12)}: ${mode} (${reason}).`);
  console.log(`${what}\n`);
  for (const recipe of recipes) {
    const result = spawnSync("just", [recipe], {
      cwd: repositoryRoot,
      stdio: "inherit",
    });
    if (result.error) {
      throw result.error;
    }
    if (result.status !== 0) {
      refuse(
        `just ${recipe}`,
        `it exited with status ${result.status}. Fix the failure on ${branch}, commit it, and run this again.`,
      );
    }
  }
  if (git("rev-parse", "HEAD") !== commit) {
    refuse(
      "bump branch",
      `a commit landed on ${branch} while the checks ran on ${commit.slice(0, 12)}, so they did not cover it. Run this again.`,
    );
  }
  if (mode === FULL) {
    recordFullPass(version, commit, rust);
  }
}

// Step 3. Every cheap check runs before the test recipes, and all of their
// problems are named in one refusal, so a release never pays for a full test
// run that a fix found afterwards repeats. A highlights section drafted with
// too many lines is the usual case: the draft is already committed on the
// branch, the refusal names how many lines to cut, and the run after the cut
// goes on to `just check-full` once. The branch is pushed only after the
// checks its tip needs have passed, so when the remote branch already holds
// this exact commit, nothing is repeated.
async function checkBump(version, branch) {
  const problems = [];
  const problem = (check, detail) => problems.push({ check, detail });

  const disagreements = versionDisagreements(await readVersionFiles(), version);
  if (disagreements.length > 0) {
    problem(
      "version files",
      `these do not say ${version}: ${disagreements.join(", ")}.`,
    );
  }

  for (const detail of readmeVersionProblems(
    await readRepositoryFile(README),
    version,
  )) {
    problem("readme", detail);
  }

  const changelog = await readRepositoryFile("CHANGELOG.md");
  const section = releaseSection(changelog, version);
  if (!section || !hasEntries(section.body)) {
    problem(
      "changelog",
      `the "${releaseHeadingPrefix(version)}" section of CHANGELOG.md has no entries.`,
    );
  } else {
    const missing = undefinedReferences(changelog, section.body);
    if (missing.length > 0) {
      problem(
        "changelog links",
        `the v${version} section references ${missing.join(", ")} with no link definition. Add a "[#N]: <url>" line for each above the first release heading.`,
      );
    }
  }

  let whatsNew = null;
  try {
    whatsNew = await readRepositoryFile(WHATS_NEW_PAGE);
  } catch (error) {
    if (error.code !== "ENOENT") {
      throw error;
    }
    problem("highlights", `${WHATS_NEW_PAGE} is missing.`);
  }
  const highlights = whatsNew && whatsNewSection(whatsNew, version);
  if (whatsNew !== null && !highlights) {
    problem(
      "highlights",
      `${WHATS_NEW_PAGE} has no "${releaseHeadingPrefix(version)}" section. Add one with ${MIN_HIGHLIGHTS} to ${MAX_HIGHLIGHTS} plain lines on ${branch}, commit it, and run this again.`,
    );
  } else if (highlights) {
    const found = highlightProblems(highlights.body);
    if (found.length > 0) {
      problem(
        "highlights",
        `the v${version} section of ${WHATS_NEW_PAGE} cannot ship: ${found.join(" ")} Rewrite it on ${branch} as ${MIN_HIGHLIGHTS} to ${MAX_HIGHLIGHTS} plain lines, each one sentence a beginner can act on, action-needed lines first and starting with "**Action needed:**". Commit it and run this again.`,
      );
    }
  }

  const failed = [...new Set(problems.map(({ check }) => check))];
  if (failed.length === 1) {
    refuse(failed[0], problems.map(({ detail }) => detail).join(" "));
  }
  if (failed.length > 1) {
    refuse(
      failed.join(", "),
      `\`just check-full\` did not run. Fix all of these on ${branch}, commit, and run this again:\n${problems.map(({ check, detail }) => `- ${check}: ${detail}`).join("\n")}`,
    );
  }

  checkSecurity(branch);
  if (isPushed(branch))
    console.log(`${branch} is already pushed at this commit.`);
  runChecks(version, branch);
}

// The remote branch must not hold a commit the local one lacks. Such a commit
// was pushed some other way, so no run of this command tested it, and pushing
// over it would fail only after a full test run.
function requireRemoteNotAhead(branch) {
  if (
    refExists(remoteBranch(branch)) &&
    run("git", ["merge-base", "--is-ancestor", remoteBranch(branch), "HEAD"])
      .status !== 0
  ) {
    refuse(
      "bump branch",
      `${REMOTE}/${branch} has commits the local ${branch} lacks, so they were pushed without this command testing them. Bring them in with \`git pull --ff-only\` and run this again.`,
    );
  }
}

function isPushed(branch) {
  return (
    refExists(remoteBranch(branch)) &&
    git("rev-parse", remoteBranch(branch)) === git("rev-parse", "HEAD")
  );
}

function pushBranch(branch) {
  if (isPushed(branch)) {
    return;
  }
  git("push", "--quiet", "--set-upstream", REMOTE, branch);
  console.log(`Pushed ${branch}.`);
}

function bumpPullRequestBody(version, branch, freshness) {
  return `Sets the version to ${version} in ${VERSION_FILES.map((file) => `\`${file}\``).join(", ")} and the version example in \`${README}\`, renames the changelog's \`## Unreleased\` section to \`## v${version} - <date>\`, and adds the release's highlights to \`${WHATS_NEW_PAGE}\`.

The version files and the README's version example agree, every \`[#N]\` in the section has a link definition, the highlights have ${MIN_HIGHLIGHTS} to ${MAX_HIGHLIGHTS} lines with action-needed lines first, and \`just check-full\` passed on this branch.

The release is reviewed here, before this merges. Commit any fix the review needs to \`${branch}\` and run \`just release-prepare ${version}\` again, which runs the checks the fix needs and pushes it, so the fix ships in this release. \`just release-publish ${version}\` refuses while any box below is unticked. Tick each box only after doing the check it names. Publishing waits for the maintainer to approve the release title and notes.

Made by \`just release-prepare ${version}\`. Once this has merged, run it again to open the release pull request into \`${MAIN}\`.

## Release checklist

${renderChecklist(freshness)}
`;
}

// The notes come from the changelog passed in: the bump branch's before the
// bump merges, and `development`'s after.
function ensureDraftRelease(version, release, changelog) {
  if (release) {
    console.log(`The draft release already exists: ${release.url}`);
    return release.url;
  }
  const tag = `v${version}`;
  const url = gh(
    "release",
    "create",
    tag,
    "--draft",
    "--target",
    MAIN,
    "--title",
    tag,
    "--notes",
    releaseNotes(changelog, version),
  );
  console.log(`Created the draft release: ${url}`);
  return url;
}

const runtime = "gcr.io/distroless/cc-debian13:nonroot";
const trivy =
  "aquasec/trivy@sha256:6c905f47039ccead7e05e9c452b9a880e02d5a410d7eb6b70fa71fd9f7f54a36";

function securityCommand(command, ...args) {
  console.log(`Checking release security with ${command} ${args.join(" ")}`);
  const result = run(command, args, { stdio: "inherit" });
  if (result.status !== 0)
    refuse(
      "security",
      `${command} failed. Resolve the findings or scanner error and retry.`,
    );
}

function checkSecurity(branch) {
  const commit = git("rev-parse", "HEAD");
  securityCommand("rustup", "update", "stable", "--no-self-update");
  securityCommand("cargo", "audit");
  securityCommand(
    "npm",
    "--prefix",
    "frontend",
    "audit",
    "--audit-level=low",
    "--include=dev",
  );
  const manifest = checked("docker", [
    "buildx",
    "imagetools",
    "inspect",
    runtime,
  ]);
  const digest = /^Digest:\s+(sha256:[a-f0-9]{64})\s*$/m.exec(manifest)?.[1];
  if (!digest) refuse("security", "Cannot identify the Distroless image.");
  const image = `${runtime}@${digest}`;
  const file = path.join(repositoryRoot, "Dockerfile");
  const source = readFileSync(file, "utf8");
  const pin =
    /^FROM gcr\.io\/distroless\/cc-debian13:nonroot@sha256:[a-f0-9]{64} AS runtime$/gm;
  if (source.match(pin)?.length !== 1)
    refuse("security", "Expected one pinned Distroless runtime in Dockerfile.");
  for (const platform of ["linux/amd64", "linux/arm64"]) {
    securityCommand(
      "docker",
      "run",
      "--rm",
      trivy,
      "image",
      "--image-src",
      "remote",
      "--platform",
      platform,
      "--scanners",
      "vuln",
      "--ignore-unfixed",
      "--exit-code",
      "1",
      image,
    );
  }
  if (
    git("branch", "--show-current") !== branch ||
    git("rev-parse", "HEAD") !== commit ||
    git("status", "--porcelain") !== ""
  )
    refuse(
      "security",
      "The checkout changed during the scans. Check your edits and retry.",
    );
  const refreshed = source.replace(pin, `FROM ${image} AS runtime`);
  if (source !== refreshed) {
    writeFileSync(file, refreshed);
    git(
      "commit",
      "--quiet",
      "-m",
      "build: refresh the scanned Distroless runtime",
      "--",
      "Dockerfile",
    );
  }
}

// Resume the open bump and recreate a draft lost to a crash.
async function prepareBump(version, branch, bump, release) {
  switchToBumpBranch(branch);
  requireRemoteNotAhead(branch);
  await applyBump(version);
  await checkBump(version, branch);
  pushBranch(branch);
  let pullUrl;
  if (bump) {
    pullUrl = bump.url;
    console.log(`The version-bump pull request is open: ${pullUrl}`);
  } else {
    pullUrl = gh(
      "pr",
      "create",
      "--base",
      DEVELOPMENT,
      "--head",
      branch,
      "--title",
      `Prepare the v${version} release`,
      "--body",
      bumpPullRequestBody(version, branch, docsFreshness()),
    );
    console.log(`Opened the version-bump pull request: ${pullUrl}`);
  }
  const releaseUrl = ensureDraftRelease(
    version,
    release,
    await readRepositoryFile("CHANGELOG.md"),
  );
  console.log(`
Next: work through the checklist on ${pullUrl}. Commit any fix the review needs to ${branch} and run \`just release-prepare ${version}\` again to test and push it. Draft the release title and notes on ${releaseUrl}; the maintainer approves them together with the v${version} highlights in ${WHATS_NEW_PAGE}. Once every box is ticked, merge the pull request into ${DEVELOPMENT} and run \`just release-prepare ${version}\` again to open the release pull request.`);
}

// `just docs-freshness main` judges the checkout, so it runs on the bump
// branch just pushed, which is what the release will merge into `main`. It
// compares against the local `main` when one exists, so that is brought up to
// date first; otherwise a stale `main` widens the reading list past what this
// release touched.
//
// The script exits 1 both when it hands over a reading list and when the
// changelog check fails, so only the first counts as a result to paste.
function docsFreshness() {
  const update = run("git", ["fetch", "--quiet", REMOTE, `${MAIN}:${MAIN}`]);
  if (update.status !== 0) {
    refuse(
      "docs-freshness",
      `could not fast-forward the local ${MAIN} to ${REMOTE}/${MAIN}: ${update.stderr.trim()}`,
    );
  }
  const result = run("sh", ["-c", `just docs-freshness ${MAIN} 2>&1`]);
  const handedList =
    result.status === 1 &&
    result.stdout.includes("Documentation freshness review required");
  if (result.status !== 0 && !handedList) {
    refuse(
      "docs-freshness",
      `\`just docs-freshness ${MAIN}\` exited with status ${result.status}:\n${result.stdout.trim()}`,
    );
  }
  return result.stdout;
}

// ---------------------------------------------------------------------------
// Step 5: the release pull request

function releasePullRequestBody(version, bump) {
  return `Releases v${version}: merges \`${DEVELOPMENT}\` into \`${MAIN}\`.

The release was reviewed on the version-bump pull request, ${bump.url}. \`just release-publish ${version}\` merges this pull request, and refuses while any box in that pull request's checklist is unticked. Publishing waits for the maintainer to approve the release title and notes.
`;
}

async function prepareRelease(version, bump, release) {
  const changelog = developmentChangelog();
  if (!releaseSection(changelog, version)) {
    refuse(
      "changelog",
      `the version-bump pull request has merged, but CHANGELOG.md on ${DEVELOPMENT} has no "${releaseHeadingPrefix(version)}" section.`,
    );
  }

  let pullUrl;
  const existing = openReleasePullRequest(version);
  if (existing) {
    pullUrl = existing.url;
    console.log(`The release pull request is already open: ${pullUrl}`);
  } else {
    pullUrl = gh(
      "pr",
      "create",
      "--base",
      MAIN,
      "--head",
      DEVELOPMENT,
      "--title",
      `Release v${version}`,
      "--body",
      releasePullRequestBody(version, bump),
    );
    console.log(`Opened the release pull request: ${pullUrl}`);
  }

  const releaseUrl = ensureDraftRelease(version, release, changelog);

  console.log(`
Next: give the maintainer the release title and notes on ${releaseUrl} to approve. \`just release-publish ${version}\` merges ${pullUrl}, and runs only after that approval.`);
}

// ---------------------------------------------------------------------------

function usage(message) {
  console.error(`release-prepare: ${message}`);
  console.error("Usage: just release-prepare <version>   (for example 2.7.0)");
  process.exit(2);
}

async function main() {
  const argv = process.argv.slice(2);
  if (argv.length !== 1) {
    usage("expected exactly one argument, the version.");
  }
  const [version] = argv;
  if (!parseVersion(version)) {
    refuse(
      "version",
      `"${version}" is not a bare semantic version such as 2.7.0.`,
    );
  }
  const branch = `docs/release-v${version}`;
  const tag = `v${version}`;

  requireCleanTree();
  git("fetch", "--quiet", "--prune", "--tags", REMOTE);
  requireNewVersion(version);

  const release = existingRelease(tag);
  if (release && !release.isDraft) {
    refuse("version", `${tag} is already published: ${release.url}`);
  }

  const bump = bumpPullRequest(branch);
  if (bump?.state === "MERGED") {
    await prepareRelease(version, bump, release);
  } else if (bump?.state === "OPEN") {
    await prepareBump(version, branch, bump, release);
  } else if (bump?.state === "CLOSED" && refExists(remoteBranch(branch))) {
    // Once the branch is gone the closed pull request is history, and the
    // next run starts over with a new one.
    refuse(
      "bump pull request",
      `${bump.url} was closed without merging. Reopen it, or delete the ${branch} branch on ${REMOTE} and locally to start over.`,
    );
  } else {
    await prepareBump(version, branch, null, release);
  }
}

try {
  await main();
} catch (error) {
  if (error instanceof Refusal) {
    console.error(error.message);
    process.exit(1);
  }
  throw error;
}
