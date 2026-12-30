import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmod,
  copyFile,
  mkdir,
  mkdtemp,
  readFile,
  rm,
  symlink,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, test } from "node:test";
import { fileURLToPath } from "node:url";

import { CHECKLIST_ITEMS, parseChecklist } from "./release-common.mjs";

const scriptsDirectory = path.dirname(fileURLToPath(import.meta.url));
const temporaryDirectories = [];
const BRANCH = "docs/release-v1.1.0";

afterEach(async () => {
  await Promise.all(
    temporaryDirectories
      .splice(0)
      .map((directory) => rm(directory, { recursive: true, force: true })),
  );
});

// Stand-ins for the GitHub CLI and `just`. The `gh` stub keeps pull requests
// and releases in a JSON file, answers in the shapes the real CLI does, and
// refuses to open a pull request from a branch the remote does not have.
const GH_STUB = `#!/usr/bin/env node
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const file = process.env.STUB_STATE;
const state = JSON.parse(fs.readFileSync(file, "utf8"));
const args = process.argv.slice(2);
state.calls.push(["gh", ...args]);
const save = () => fs.writeFileSync(file, JSON.stringify(state, null, 2));
const option = (name) => { const i = args.indexOf(name); return i === -1 ? undefined : args[i + 1]; };
const [noun, verb] = args;
if (noun === "pr" && verb === "list") {
  const wanted = option("--state");
  const pulls = state.pulls.filter((pull) =>
    pull.head === option("--head") && pull.base === option("--base") &&
    (wanted === "all" || pull.state === wanted.toUpperCase()));
  save();
  console.log(JSON.stringify(pulls.map(({ number, url, state, title }) => ({ number, url, state, title }))));
} else if (noun === "pr" && verb === "create") {
  if (process.env.STUB_FAIL_PR_CREATE) { save(); console.error("HTTP 502"); process.exit(1); }
  const head = option("--head");
  const remote = execFileSync("git", ["ls-remote", "--heads", "origin", head], { encoding: "utf8" });
  if (!remote.trim()) { save(); console.error("head branch not pushed: " + head); process.exit(1); }
  const number = state.pulls.length + 1;
  const url = "https://github.test/pull/" + number;
  state.pulls.push({ number, url, state: "OPEN", base: option("--base"), head, title: option("--title"), body: option("--body") });
  save();
  console.log(url);
} else if (noun === "release" && verb === "view") {
  const release = state.releases.find((candidate) => candidate.tag === args[2]);
  save();
  if (!release) { console.error("release not found"); process.exit(1); }
  console.log(JSON.stringify({ isDraft: release.isDraft, url: release.url }));
} else if (noun === "release" && verb === "create") {
  if (process.env.STUB_FAIL_RELEASE_CREATE) { save(); console.error("HTTP 502"); process.exit(1); }
  const url = "https://github.test/releases/untagged-" + (state.releases.length + 1);
  state.releases.push({ tag: args[2], isDraft: args.includes("--draft"), target: option("--target"), title: option("--title"), notes: option("--notes"), url });
  save();
  console.log(url);
} else {
  save();
  console.error("gh stub: unexpected " + args.join(" "));
  process.exit(3);
}
`;

const JUST_STUB = `#!/usr/bin/env node
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const file = process.env.STUB_STATE;
const state = JSON.parse(fs.readFileSync(file, "utf8"));
const args = process.argv.slice(2);
const head = execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
state.calls.push(["just", ...args, head]);
fs.writeFileSync(file, JSON.stringify(state, null, 2));
if (args[0] === "check-full") {
  console.log("stub check-full");
  if (process.env.STUB_COMMIT_DURING_CHECK) {
    execFileSync("git", ["commit", "--quiet", "--allow-empty", "-m", "meanwhile"]);
  }
  if (process.env.STUB_EDIT_DURING_CHECK) {
    fs.writeFileSync("docs/meanwhile.md", "meanwhile");
  }
  process.exit(Number(process.env.STUB_CHECK_FULL_EXIT ?? 0));
}
if (args[0] === "_check-scripts" || args[0] === "_check-manual") {
  process.exit(args[0] === process.env.STUB_FAIL_RECIPE ? 1 : 0);
}
if (args[0] === "docs-freshness" && args[1] === "main") {
  if (process.env.STUB_FRESHNESS_CHANGELOG_ONLY) {
    console.error("Documentation freshness check failed: no user-facing surface changed since main, but the changelog needs an entry.");
    process.exit(1);
  }
  console.error("Documentation freshness review required: 1 user-facing surface(s) changed since main.");
  console.error("  docs/user-vault/Some note.md  (UNTOUCHED)");
  process.exit(Number(process.env.STUB_FRESHNESS_EXIT ?? 1));
}
console.error("just stub: unexpected " + args.join(" "));
process.exit(3);
`;

// The Rust compiler, for the version the suite ran with.
const RUSTC_STUB = `#!/usr/bin/env node
if (process.env.STUB_RUSTC === "broken") process.exit(1);
console.log("rustc " + (process.env.STUB_RUSTC ?? "1.0.0"));
`;

const CARGO_TOML = `[package]
name = "hatchdoor"
version = "1.0.0"
edition = "2024"
keywords = ["markdown"]

[dependencies]
serde = { version = "1.0.0" }
`;

const CARGO_LOCK = `version = 4

[[package]]
name = "hatchdoor"
version = "1.0.0"
dependencies = [
 "serde",
]

[[package]]
name = "serde"
version = "1.0.0"
`;

const PACKAGE_JSON = `${JSON.stringify({ name: "frontend", private: true, version: "1.0.0", dependencies: { left: "1.0.0" } }, null, 2)}\n`;

const PACKAGE_LOCK = `${JSON.stringify(
  {
    name: "frontend",
    version: "1.0.0",
    lockfileVersion: 3,
    requires: true,
    packages: {
      "": { name: "frontend", version: "1.0.0" },
      "node_modules/left": { version: "1.0.0" },
    },
  },
  null,
  2,
)}\n`;

const CHANGELOG = `# Changelog

## Unreleased

### Added
- A new thing. [#12]
- Another thing, with more to say. It goes on.

### Fixed
- An old thing. [#3]

[#12]: https://github.test/issues/12

## v1.0.0 - 2026-01-01

### Added
- The first thing. [#3]

[#3]: https://github.test/issues/3
`;

const WHATS_NEW = `# What's new

Intro.

## v1.0.0 - 2026-01-01

- One.
- Two.
- Three.
`;

const WHATS_NEW_PATH = "docs/user-vault/What's new.md";

const README = `# Hatchdoor

    image: hatchdoor:latest   # also version tags, e.g. 1.0.0

Upgrade from 0.9.0 first.
`;

function git(root, ...args) {
  const result = spawnSync("git", args, { cwd: root, encoding: "utf8" });
  assert.equal(
    result.status,
    0,
    `git ${args.join(" ")} failed: ${result.stderr}`,
  );
  return result.stdout.trim();
}

async function write(root, file, contents) {
  const absolute = path.join(root, file);
  await mkdir(path.dirname(absolute), { recursive: true });
  await writeFile(absolute, contents);
}

const GIT_IDENTITY = {
  GIT_AUTHOR_NAME: "Release Test",
  GIT_AUTHOR_EMAIL: "release@test.invalid",
  GIT_COMMITTER_NAME: "Release Test",
  GIT_COMMITTER_EMAIL: "release@test.invalid",
};

// A clone whose `origin` is a local bare repository holding `main` and
// `development` and a v1.0.0 tag, with the checkout on `development`.
async function fixture({
  changelog = CHANGELOG,
  cargoLock = CARGO_LOCK,
  whatsNew = WHATS_NEW,
} = {}) {
  const base = await mkdtemp(path.join(tmpdir(), "hatchdoor-release-prepare-"));
  temporaryDirectories.push(base);
  const origin = path.join(base, "origin.git");
  const root = path.join(base, "work");
  const bin = path.join(base, "bin");
  const state = path.join(base, "state.json");

  spawnSync("git", [
    "init",
    "--quiet",
    "--bare",
    "--initial-branch=main",
    origin,
  ]);
  spawnSync("git", ["init", "--quiet", "--initial-branch=main", root]);
  git(root, "remote", "add", "origin", origin);
  git(root, "config", "user.name", GIT_IDENTITY.GIT_AUTHOR_NAME);
  git(root, "config", "user.email", GIT_IDENTITY.GIT_AUTHOR_EMAIL);

  await write(root, "Cargo.toml", CARGO_TOML);
  await write(root, "Cargo.lock", cargoLock);
  await write(root, "frontend/package.json", PACKAGE_JSON);
  await write(root, "frontend/package-lock.json", PACKAGE_LOCK);
  await write(root, "CHANGELOG.md", changelog);
  await write(root, "README.md", README);
  await write(
    root,
    "Dockerfile",
    `FROM gcr.io/distroless/cc-debian13:nonroot@sha256:${"a".repeat(64)} AS runtime\n`,
  );
  if (whatsNew !== null) {
    await write(root, WHATS_NEW_PATH, whatsNew);
  }
  await write(root, ".env.example", "# A setting.\nSETTING=\n");
  for (const script of [
    "check-mode.mjs",
    "git-changes.mjs",
    "release-common.mjs",
    "release-prepare.mjs",
  ]) {
    await mkdir(path.join(root, "scripts"), { recursive: true });
    await copyFile(
      path.join(scriptsDirectory, script),
      path.join(root, "scripts", script),
    );
  }
  git(root, "add", ".");
  git(root, "commit", "--quiet", "-m", "v1.0.0");
  git(root, "tag", "v1.0.0");
  git(root, "switch", "--quiet", "--create", "development");
  git(root, "push", "--quiet", "origin", "main", "development", "--tags");

  await write(bin, "gh", GH_STUB);
  for (const command of ["rustup", "docker", "cargo", "npm"]) {
    await write(
      bin,
      command,
      `#!/bin/sh
if [ "$1" = buildx ]; then
  echo "Digest: sha256:${"a".repeat(64)}"
elif [ "$1" = run ] && [ -n "$CHANGE_DURING_SCAN" ]; then
  echo edit >> Dockerfile
  if [ "$CHANGE_DURING_SCAN" = commit ]; then
    git commit -qm edit -- Dockerfile
  fi
elif [ "$FAIL_SCAN" = "${command}" ]; then
  exit 1
fi
`,
    );
    await chmod(path.join(bin, command), 0o755);
  }
  await write(bin, "just", JUST_STUB);
  await write(bin, "rustc", RUSTC_STUB);
  await chmod(path.join(bin, "rustc"), 0o755);
  await chmod(path.join(bin, "gh"), 0o755);
  await chmod(path.join(bin, "just"), 0o755);
  await writeFile(
    state,
    JSON.stringify({ pulls: [], releases: [], calls: [] }),
  );

  return { root, origin, bin, state };
}

function prepare(context, args = ["1.1.0"], env = {}) {
  return spawnSync(process.execPath, ["scripts/release-prepare.mjs", ...args], {
    cwd: context.root,
    encoding: "utf8",
    env: {
      ...process.env,
      ...GIT_IDENTITY,
      PATH: `${context.bin}${path.delimiter}${process.env.PATH}`,
      STUB_STATE: context.state,
      ...env,
    },
  });
}

async function stubState(context) {
  return JSON.parse(await readFile(context.state, "utf8"));
}

async function calls(context, tool, verb) {
  return (await stubState(context)).calls.filter(
    (call) => call[0] === tool && call[1] === verb,
  );
}

function assertRefused(result, check) {
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(
    result.stderr,
    new RegExp(`release-prepare refused \\(${check}\\)`),
  );
}

// Merges the bump the way GitHub would, as far as this script can tell: the
// branch lands on `development` and the pull request reads MERGED.
async function mergeBump(context) {
  git(context.root, "fetch", "--quiet", "origin");
  git(
    context.root,
    "push",
    "--quiet",
    "origin",
    `origin/${BRANCH}:refs/heads/development`,
  );
  const state = await stubState(context);
  state.pulls.find((pull) => pull.head === BRANCH).state = "MERGED";
  await writeFile(context.state, JSON.stringify(state));
}

function today() {
  const now = new Date();
  const pad = (value) => String(value).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

test("refreshes the runtime pin even when resuming an already pushed bump", async () => {
  const context = await fixture();
  const first = prepare(context);
  assert.equal(first.status, 0, first.stderr);
  const digest = "b".repeat(64);
  await write(
    context.bin,
    "docker",
    `#!/bin/sh
if [ "$1" = buildx ]; then
  echo 'Digest: sha256:${digest}'
else
  echo "$@" >> "$STUB_STATE.scans"
fi\n`,
  );
  const resumed = prepare(context);
  assert.equal(resumed.status, 0, resumed.stderr);
  const scans = (await readFile(context.state + ".scans", "utf8"))
    .trim()
    .split("\n");
  assert.equal(scans.length, 2);
  for (const [index, arch] of ["amd64", "arm64"].entries()) {
    assert.ok(scans[index].includes(`--platform linux/${arch} `));
    assert.ok(scans[index].includes("--exit-code 1 "));
    assert.ok(
      scans[index].endsWith(
        `gcr.io/distroless/cc-debian13:nonroot@sha256:${digest}`,
      ),
    );
  }
  assert.ok(
    git(context.root, "show", `origin/${BRANCH}:Dockerfile`).includes(digest),
  );
  assert.equal((await calls(context, "just", "check-full")).length, 2);
});

test("refuses edits and commits during scans", async () => {
  for (const CHANGE_DURING_SCAN of ["edit", "commit"]) {
    const context = await fixture();
    assertRefused(
      prepare(context, ["1.1.0"], { CHANGE_DURING_SCAN }),
      "security",
    );
    assert.match(
      await readFile(path.join(context.root, "Dockerfile"), "utf8"),
      /edit/,
    );
  }
});

test("security checks fail closed before pushing a bump", async () => {
  const context = await fixture();
  for (const FAIL_SCAN of ["rustup", "cargo", "npm", "docker"]) {
    assertRefused(prepare(context, ["1.1.0"], { FAIL_SCAN }), "security");
    assert.equal((await stubState(context)).pulls.length, 0);
    assert.equal((await calls(context, "just", "check-full")).length, 0);
  }
});

test("opens the bump with the checklist and draft release, ships a review fix through it, then opens the release pull request, without duplicating any", async () => {
  const context = await fixture();

  const first = prepare(context);
  assert.equal(first.status, 0, first.stderr);
  assert.equal(git(context.root, "branch", "--show-current"), BRANCH);
  assert.equal(
    git(context.root, "rev-parse", "HEAD"),
    git(context.root, "rev-parse", `origin/${BRANCH}`),
  );
  assert.equal(
    git(context.root, "rev-list", "--count", "origin/development..HEAD"),
    "1",
  );
  assert.equal(
    git(context.root, "log", "-1", "--format=%s"),
    "docs: prepare the v1.1.0 release",
  );

  const diff = git(
    context.root,
    "diff",
    "--unified=0",
    "origin/development",
    "HEAD",
  );
  const removed = diff.split("\n").filter((line) => /^-[^-]/.test(line));
  const added = diff.split("\n").filter((line) => /^\+[^+]/.test(line));
  assert.deepEqual(removed, [
    "-## Unreleased",
    '-version = "1.0.0"',
    '-version = "1.0.0"',
    "-    image: hatchdoor:latest   # also version tags, e.g. 1.0.0",
    // package-lock.json sorts first and declares the version twice.
    '-  "version": "1.0.0",',
    '-      "version": "1.0.0"',
    '-  "version": "1.0.0",',
  ]);
  assert.deepEqual(added, [
    `+## v1.1.0 - ${today()}`,
    '+version = "1.1.0"',
    '+version = "1.1.0"',
    "+    image: hatchdoor:latest   # also version tags, e.g. 1.1.0",
    // The highlights drafted from the Unreleased entries.
    `+## v1.1.0 - ${today()}`,
    "+- A new thing.",
    "+- Another thing, with more to say.",
    "+- An old thing.",
    // package-lock.json sorts first and declares the version twice.
    '+  "version": "1.1.0",',
    '+      "version": "1.1.0"',
    '+  "version": "1.1.0",',
  ]);

  let state = await stubState(context);
  assert.equal(state.pulls.length, 1);
  const bump = state.pulls[0];
  assert.equal(bump.base, "development");
  assert.equal(bump.head, BRANCH);
  assert.doesNotMatch(bump.body, /close/i);
  const checklist = parseChecklist(bump.body);
  assert.deepEqual(checklist.missing, []);
  assert.equal(checklist.items.length, CHECKLIST_ITEMS.length);
  assert.ok(checklist.items.every((item) => !item.checked));
  assert.match(
    bump.body,
    /^ {4}docs\/user-vault\/Some note\.md {2}\(UNTOUCHED\)$/m,
  );
  assert.equal((await calls(context, "just", "check-full")).length, 1);

  const freshness = await calls(context, "just", "docs-freshness");
  assert.equal(freshness.length, 1);
  assert.equal(
    freshness[0].at(-1),
    git(context.root, "rev-parse", `origin/${BRANCH}`),
    "reviews the bump branch",
  );

  assert.equal(state.releases.length, 1);
  assert.deepEqual(
    {
      tag: state.releases[0].tag,
      isDraft: state.releases[0].isDraft,
      title: state.releases[0].title,
      target: state.releases[0].target,
    },
    { tag: "v1.1.0", isDraft: true, title: "v1.1.0", target: "main" },
  );
  assert.equal(
    state.releases[0].notes,
    "### Added\n- A new thing. [#12]\n- Another thing, with more to say. It goes on.\n\n### Fixed\n- An old thing. [#3]\n\n[#12]: https://github.test/issues/12\n\n[#3]: https://github.test/issues/3\n",
  );

  const waiting = prepare(context);
  assert.equal(waiting.status, 0, waiting.stderr);
  assert.match(waiting.stdout, /is open: https:\/\/github\.test\/pull\/1/);
  assert.match(waiting.stdout, /draft release already exists/);
  state = await stubState(context);
  assert.equal(state.pulls.length, 1);
  assert.equal(state.releases.length, 1);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
  assert.equal((await calls(context, "just", "docs-freshness")).length, 1);

  // The review finds a stale note and fixes it on the bump branch.
  await write(context.root, "docs/user-vault/Some note.md", "Fixed.\n");
  git(context.root, "add", ".");
  git(context.root, "commit", "--quiet", "-m", "docs: fix a stale note");
  const fix = git(context.root, "rev-parse", "HEAD");
  const pushed = prepare(context);
  assert.equal(pushed.status, 0, pushed.stderr);
  assert.equal(
    git(context.root, "ls-remote", "--heads", "origin", BRANCH).split(/\s/)[0],
    fix,
    "pushes the fix to the bump branch",
  );
  const checks = await calls(context, "just", "check-full");
  assert.equal(checks.length, 2);
  assert.equal(checks[1].at(-1), fix, "tests the fix before pushing it");
  state = await stubState(context);
  assert.equal(state.pulls.length, 1);
  assert.equal(state.releases.length, 1);

  await mergeBump(context);
  // The local main falls behind origin, as it does between releases.
  git(
    context.root,
    "push",
    "--quiet",
    "origin",
    "origin/development:refs/heads/main",
  );
  const released = prepare(context);
  assert.equal(released.status, 0, released.stderr);
  assert.equal(
    git(context.root, "branch", "--show-current"),
    BRANCH,
    "stays on the starting branch",
  );

  state = await stubState(context);
  assert.equal(state.pulls.length, 2);
  const release = state.pulls[1];
  assert.equal(release.base, "main");
  assert.equal(release.head, "development");
  assert.equal(release.title, "Release v1.1.0");
  assert.doesNotMatch(release.body, /close/i);
  assert.match(release.body, /https:\/\/github\.test\/pull\/1/);
  assert.equal(
    parseChecklist(release.body).items.length,
    0,
    "the release pull request carries no checklist",
  );
  assert.equal(state.releases.length, 1);
  assert.equal((await calls(context, "just", "docs-freshness")).length, 1);

  const again = prepare(context);
  assert.equal(again.status, 0, again.stderr);
  assert.match(again.stdout, /already open: https:\/\/github\.test\/pull\/2/);
  assert.match(again.stdout, /draft release already exists/);
  state = await stubState(context);
  assert.equal(state.pulls.length, 2);
  assert.equal(state.releases.length, 1);
  assert.equal(
    (await calls(context, "gh", "pr")).filter((call) => call[2] === "merge")
      .length,
    0,
  );
});

test("fast-forwards the local main before the docs-freshness run", async () => {
  const context = await fixture();
  // A release landed on main since this clone last fetched it.
  git(context.root, "switch", "--quiet", "--create", "hotfix", "main");
  await write(context.root, "hotfix.txt", "x\n");
  git(context.root, "add", ".");
  git(context.root, "commit", "--quiet", "-m", "hotfix");
  git(context.root, "push", "--quiet", "origin", "hotfix:main");
  git(context.root, "switch", "--quiet", "development");
  git(context.root, "branch", "--quiet", "-D", "hotfix");
  git(context.root, "fetch", "--quiet", "origin");
  assert.notEqual(
    git(context.root, "rev-parse", "main"),
    git(context.root, "rev-parse", "origin/main"),
  );

  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(
    git(context.root, "rev-parse", "main"),
    git(context.root, "rev-parse", "origin/main"),
  );
});

test("a run that opened the bump but failed to create the draft release creates it on the re-run", async () => {
  const context = await fixture();
  const failed = prepare(context, ["1.1.0"], { STUB_FAIL_RELEASE_CREATE: "1" });
  assert.notEqual(failed.status, 0);
  let state = await stubState(context);
  assert.equal(state.pulls.length, 1);
  assert.equal(state.releases.length, 0);

  const resumed = prepare(context);
  assert.equal(resumed.status, 0, resumed.stderr);
  state = await stubState(context);
  assert.equal(state.pulls.length, 1);
  assert.equal(state.releases.length, 1);
  assert.equal(state.releases[0].isDraft, true);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
});

test("refuses a dirty working tree", async () => {
  const context = await fixture();
  await write(context.root, "stray.txt", "x\n");
  assertRefused(prepare(context), "clean working tree");
  assert.match(prepare(context).stderr, /stray\.txt/);
});

test("refuses a version that is not bare or not higher than the last tag", async () => {
  const context = await fixture();
  for (const version of ["v1.1.0", "1.1", "1.1.0-rc.1"]) {
    const result = prepare(context, [version]);
    assertRefused(result, "version");
    assert.match(result.stderr, /not a bare semantic version/);
  }
  for (const version of ["1.0.0", "0.9.9"]) {
    const result = prepare(context, [version]);
    assertRefused(result, "version");
    assert.match(
      result.stderr,
      /not higher than the latest release tag, v1\.0\.0/,
    );
  }
  assert.equal((await stubState(context)).calls.length, 0);
});

test("refuses a version that is already published", async () => {
  const context = await fixture();
  const state = await stubState(context);
  state.releases.push({
    tag: "v1.1.0",
    isDraft: false,
    url: "https://github.test/releases/tag/v1.1.0",
  });
  await writeFile(context.state, JSON.stringify(state));
  const result = prepare(context);
  assertRefused(result, "version");
  assert.match(result.stderr, /already published/);
});

test("refuses when Unreleased has no entries on development", async () => {
  const context = await fixture({
    changelog:
      "# Changelog\n\n## Unreleased\n\n### Added\n\n## v1.0.0 - 2026-01-01\n\n- First. [#3]\n\n[#3]: https://x\n",
  });
  const result = prepare(context);
  assertRefused(result, "changelog");
  assert.match(result.stderr, /has no entries, so there is nothing to release/);
  assert.equal(git(context.root, "branch", "--list", BRANCH), "");
});

test("refuses when a version file cannot be set", async () => {
  const context = await fixture({
    cargoLock: CARGO_LOCK.replace('name = "hatchdoor"', 'name = "renamed"'),
  });
  const result = prepare(context);
  assertRefused(result, "version files");
  assert.match(result.stderr, /Cargo\.lock/);
  assert.equal((await stubState(context)).pulls.length, 0);
});

test("refuses a section whose references lack a link definition, before running the tests", async () => {
  const context = await fixture({
    changelog: CHANGELOG.replace(
      "An old thing. [#3]",
      "An old thing. [#3] [#99]",
    ),
  });
  const result = prepare(context);
  assertRefused(result, "changelog links");
  assert.match(result.stderr, /references #99 with no link definition/);
  assert.equal((await calls(context, "just", "check-full")).length, 0);
  assert.equal(git(context.root, "ls-remote", "--heads", "origin", BRANCH), "");
});

test("refuses a resumed bump whose release section was emptied", async () => {
  const context = await fixture();
  assert.equal(
    prepare(context, ["1.1.0"], { STUB_CHECK_FULL_EXIT: "1" }).status,
    1,
  );
  const file = path.join(context.root, "CHANGELOG.md");
  await writeFile(
    file,
    (await readFile(file, "utf8")).replace(
      /^- (A new|Another|An old) thing.*\n/gm,
      "",
    ),
  );
  git(context.root, "commit", "--quiet", "-am", "emptied by hand");
  const result = prepare(context);
  assertRefused(result, "changelog");
  assert.match(
    result.stderr,
    /"## v1\.1\.0 - " section of CHANGELOG\.md has no entries/,
  );
});

test("a failed check-full stops before the push, and the re-run resumes without a second bump commit", async () => {
  const context = await fixture();
  const failed = prepare(context, ["1.1.0"], { STUB_CHECK_FULL_EXIT: "1" });
  assertRefused(failed, "just check-full");
  assert.match(failed.stderr, /exited with status 1/);
  assert.equal(git(context.root, "ls-remote", "--heads", "origin", BRANCH), "");
  assert.equal((await stubState(context)).pulls.length, 0);

  git(context.root, "switch", "--quiet", "development");
  const resumed = prepare(context);
  assert.equal(resumed.status, 0, resumed.stderr);
  assert.match(resumed.stdout, /Resuming on docs\/release-v1\.1\.0/);
  assert.equal(
    git(context.root, "rev-list", "--count", "origin/development..HEAD"),
    "1",
  );
  assert.equal((await stubState(context)).pulls.length, 1);
  assert.equal((await calls(context, "just", "check-full")).length, 2);
});

test("a run that pushed but failed to open the pull request opens it on the re-run", async () => {
  const context = await fixture();
  const failed = prepare(context, ["1.1.0"], { STUB_FAIL_PR_CREATE: "1" });
  assert.notEqual(failed.status, 0);
  assert.notEqual(
    git(context.root, "ls-remote", "--heads", "origin", BRANCH),
    "",
  );

  // A fresh clone has no local branch, so it resumes from the remote one.
  git(context.root, "switch", "--quiet", "development");
  git(context.root, "branch", "--quiet", "-D", BRANCH);
  const resumed = prepare(context);
  assert.equal(resumed.status, 0, resumed.stderr);
  assert.match(resumed.stdout, /checked out from origin/);
  assert.match(resumed.stdout, /already pushed at this commit/);
  assert.equal(
    git(context.root, "rev-list", "--count", "origin/development..HEAD"),
    "1",
  );
  assert.equal((await stubState(context)).pulls.length, 1);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
});

test("refuses before testing when the remote bump branch holds an untested commit", async () => {
  const context = await fixture();
  assert.equal(prepare(context).status, 0);
  // A commit pushed to the bump branch from another clone.
  git(context.root, "switch", "--quiet", "--detach");
  await write(context.root, "elsewhere.txt", "x\n");
  git(context.root, "add", ".");
  git(context.root, "commit", "--quiet", "-m", "pushed elsewhere");
  git(context.root, "push", "--quiet", "origin", `HEAD:refs/heads/${BRANCH}`);
  git(context.root, "switch", "--quiet", BRANCH);

  const result = prepare(context);
  assertRefused(result, "bump branch");
  assert.match(result.stderr, /git pull --ff-only/);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
});

test("a closed bump pull request blocks until its branch is deleted", async () => {
  const context = await fixture();
  assert.equal(prepare(context).status, 0);
  const state = await stubState(context);
  state.pulls[0].state = "CLOSED";
  await writeFile(context.state, JSON.stringify(state));

  const blocked = prepare(context);
  assertRefused(blocked, "bump pull request");
  assert.match(blocked.stderr, /closed without merging/);

  git(context.root, "switch", "--quiet", "development");
  git(context.root, "branch", "--quiet", "-D", BRANCH);
  git(context.root, "push", "--quiet", "origin", "--delete", BRANCH);
  const restarted = prepare(context);
  assert.equal(restarted.status, 0, restarted.stderr);
  assert.equal((await stubState(context)).pulls.length, 2);
});

test("a failing docs-freshness run refuses and opens nothing, and the re-run does not test again", async () => {
  const context = await fixture();
  const result = prepare(context, ["1.1.0"], { STUB_FRESHNESS_EXIT: "2" });
  assertRefused(result, "docs-freshness");
  let state = await stubState(context);
  assert.equal(state.pulls.length, 0);
  assert.equal(state.releases.length, 0);
  assert.equal(git(context.root, "branch", "--show-current"), BRANCH);

  const resumed = prepare(context);
  assert.equal(resumed.status, 0, resumed.stderr);
  state = await stubState(context);
  assert.equal(state.pulls.length, 1);
  assert.equal(state.releases.length, 1);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
});

test("refuses a resumed bump whose version files no longer agree", async () => {
  const context = await fixture();
  assert.equal(
    prepare(context, ["1.1.0"], { STUB_CHECK_FULL_EXIT: "1" }).status,
    1,
  );
  const file = path.join(context.root, "frontend/package.json");
  await writeFile(
    file,
    (await readFile(file, "utf8")).replace(
      '"version": "1.1.0"',
      '"version": "1.0.9"',
    ),
  );
  git(context.root, "commit", "--quiet", "-am", "a hand edit after the bump");

  const result = prepare(context);
  assertRefused(result, "version files");
  assert.match(
    result.stderr,
    /these do not say 1\.1\.0: frontend\/package\.json \(1\.0\.9\)/,
  );
  assert.equal((await calls(context, "just", "check-full")).length, 1);
  assert.equal((await stubState(context)).pulls.length, 0);
});

test("refuses when the open release pull request belongs to another version", async () => {
  const context = await fixture();
  assert.equal(prepare(context).status, 0);
  await mergeBump(context);
  const state = await stubState(context);
  state.pulls.push({
    number: 9,
    url: "https://github.test/pull/9",
    state: "OPEN",
    base: "main",
    head: "development",
    title: "Release v1.0.5",
    body: "",
  });
  await writeFile(context.state, JSON.stringify(state));

  const result = prepare(context);
  assertRefused(result, "release pull request");
  assert.match(result.stderr, /"Release v1\.0\.5", not "Release v1\.1\.0"/);
  assert.equal((await stubState(context)).pulls.length, 2);
});

test("a docs-freshness exit 1 without a reading list is a failure, not a result", async () => {
  const context = await fixture();
  const result = prepare(context, ["1.1.0"], {
    STUB_FRESHNESS_CHANGELOG_ONLY: "1",
  });
  assertRefused(result, "docs-freshness");
  assert.match(result.stderr, /changelog needs an entry/);
  assert.equal((await stubState(context)).pulls.length, 0);
});

test("drafts the highlights above older releases, and keeps a section written before the bump", async () => {
  const context = await fixture();
  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  const page = await readFile(path.join(context.root, WHATS_NEW_PATH), "utf8");
  assert.equal(
    page,
    `# What's new\n\nIntro.\n\n## v1.1.0 - ${today()}\n\n- A new thing.\n- Another thing, with more to say.\n- An old thing.\n\n## v1.0.0 - 2026-01-01\n\n- One.\n- Two.\n- Three.\n`,
  );

  const written = await fixture({
    whatsNew: `${WHATS_NEW.replace("Intro.\n", "Intro.\n\n## v1.1.0 - 2026-02-02\n\n- **Action needed:** Hand.\n- Written.\n- Lines.\n")}`,
  });
  const before = await readFile(
    path.join(written.root, WHATS_NEW_PATH),
    "utf8",
  );
  const kept = prepare(written);
  assert.equal(kept.status, 0, kept.stderr);
  assert.equal(
    await readFile(path.join(written.root, WHATS_NEW_PATH), "utf8"),
    before,
  );
});

test("drafts entries under a breaking-changes heading first, as action needed", async () => {
  const changelog = CHANGELOG.replace(
    "- Another thing, with more to say. It goes on.\n",
    "",
  ).replace(
    "### Added",
    "### ⚠️ Breaking changes — action required on upgrade\n- Move the data folder first ([#12]).\n\n### Added",
  );
  const context = await fixture({ changelog });
  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  const page = await readFile(path.join(context.root, WHATS_NEW_PATH), "utf8");
  assert.match(
    page,
    /## v1\.1\.0 - .*\n\n- \*\*Action needed:\*\* Move the data folder first\.\n- A new thing\.\n- An old thing\.\n/,
  );
});

test("refuses a draft with too few lines, before running the tests", async () => {
  const changelog = CHANGELOG.replace(
    "- Another thing, with more to say. It goes on.\n",
    "",
  );
  const context = await fixture({ changelog });
  const first = prepare(context);
  assertRefused(first, "highlights");
  assert.match(
    first.stderr,
    /it has 2 lines; a release has 3 to 6\. Add 1 or more\./,
  );
  assert.equal((await calls(context, "just", "check-full")).length, 0);
  assert.equal((await stubState(context)).pulls.length, 0);

  // The fix is committed on the bump branch, and the next run carries on.
  const pagePath = path.join(context.root, WHATS_NEW_PATH);
  const page = await readFile(pagePath, "utf8");
  await writeFile(
    pagePath,
    page.replace("- An old thing.\n", "- An old thing.\n- A third line.\n"),
  );
  git(context.root, "commit", "--quiet", "-am", "docs: fix the highlights");
  const second = prepare(context);
  assert.equal(second.status, 0, second.stderr);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
  assert.equal((await stubState(context)).pulls.length, 1);
});

test("refuses when the What's new page is missing", async () => {
  const context = await fixture({ whatsNew: null });
  const result = prepare(context);
  assertRefused(result, "highlights");
  assert.match(result.stderr, /What's new\.md is missing/);
});

test("stops a 13-line draft before check-full, naming the cut, and the run after the cut tests once", async () => {
  const extra = Array.from(
    { length: 10 },
    (_, index) => `- Extra ${index}.`,
  ).join("\n");
  const changelog = CHANGELOG.replace("### Fixed\n", `${extra}\n\n### Fixed\n`);
  const context = await fixture({ changelog });
  const first = prepare(context);
  assertRefused(first, "highlights");
  assert.match(
    first.stderr,
    /it has 13 lines; a release has 3 to 6\. Cut 7 or more/,
  );
  assert.equal((await calls(context, "just", "check-full")).length, 0);
  assert.equal((await stubState(context)).pulls.length, 0);

  // The draft is committed on the bump branch, every entry in it.
  const pagePath = path.join(context.root, WHATS_NEW_PATH);
  const page = await readFile(pagePath, "utf8");
  assert.equal(git(context.root, "status", "--porcelain"), "");
  assert.match(page, /- Extra 9\.\n/);

  // The maintainer keeps five lines and commits; the next run tests once.
  const cut = page.replace(/- Extra [2-9]\.\n/g, "");
  await writeFile(pagePath, cut);
  git(context.root, "commit", "--quiet", "-am", "docs: cut the highlights");
  const second = prepare(context);
  assert.equal(second.status, 0, second.stderr);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
  assert.equal((await stubState(context)).pulls.length, 1);
});

test("the bump sets the README's version example and leaves other versions alone", async () => {
  const context = await fixture();
  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(
    await readFile(path.join(context.root, "README.md"), "utf8"),
    README.replace("e.g. 1.0.0", "e.g. 1.1.0"),
  );
  assert.match(
    git(context.root, "show", "--name-only", "--format=", "HEAD"),
    /^README\.md$/m,
  );
});

test("names every failing cheap check in one refusal, before running the tests", async () => {
  const extra = Array.from(
    { length: 5 },
    (_, index) => `- Extra ${index}.`,
  ).join("\n");
  const changelog = CHANGELOG.replace("### Fixed\n", `${extra}\n\n### Fixed\n`);
  const context = await fixture({ changelog });
  assertRefused(prepare(context), "highlights");

  // Stale README examples and a deleted page on the resumed bump are all
  // reported, each check named once.
  await writeFile(
    path.join(context.root, "README.md"),
    `${README}Or pin it, e.g. 1.0.0.\n`,
  );
  await rm(path.join(context.root, WHATS_NEW_PATH));
  git(context.root, "commit", "--quiet", "-am", "docs: break the release");
  const result = prepare(context);
  assertRefused(result, "readme, highlights");
  assert.match(result.stderr, /`just check-full` did not run/);
  assert.match(
    result.stderr,
    /- readme: README\.md gives 1\.0\.0 as a version example where it should say 1\.1\.0\./,
  );
  assert.match(
    result.stderr,
    /- highlights: docs\/user-vault\/What's new\.md is missing\./,
  );
  assert.equal((await calls(context, "just", "check-full")).length, 0);
});

const BUMPED_README = README.replace("e.g. 1.0.0", "e.g. 1.1.0");

// A bump branch whose full suite has passed once, with its pull request open.
async function passedBump() {
  const context = await fixture();
  const first = prepare(context);
  assert.equal(first.status, 0, first.stderr);
  return context;
}

// Commits the given files, `{ path: contents }`, on the bump branch, and
// returns the commit.
async function commitFix(context, files) {
  for (const [file, contents] of Object.entries(files)) {
    await write(context.root, file, contents);
  }
  git(context.root, "add", ".");
  git(context.root, "commit", "--quiet", "-m", "a review fix");
  return git(context.root, "rev-parse", "HEAD");
}

// The check recipes run on one commit, in order.
async function recipesRunOn(context, commit) {
  return (await stubState(context)).calls
    .filter(
      (call) =>
        call[0] === "just" &&
        call[1].includes("check") &&
        call.at(-1) === commit,
    )
    .map((call) => call[1]);
}

function pushedCommit(context) {
  return git(context.root, "ls-remote", "--heads", "origin", BRANCH).split(
    /\s/,
  )[0];
}

function suiteMarker(context) {
  return path.resolve(
    context.root,
    git(
      context.root,
      "rev-parse",
      "--git-path",
      "hatchdoor-release/v1.1.0/suite-passed",
    ),
  );
}

test("a fix to documentation and .env.example is pushed after the script checks alone", async () => {
  const context = await passedBump();
  const passed = git(context.root, "rev-parse", "HEAD");
  const fix = await commitFix(context, {
    "README.md": `${BUMPED_README}\nOne more line.\n`,
    ".env.example": "# A setting, explained better.\nSETTING=\n",
  });

  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(await recipesRunOn(context, fix), ["_check-scripts"]);
  assert.equal(pushedCommit(context), fix);
  assert.match(result.stdout, /docs-only/);
  assert.ok(result.stdout.includes(passed.slice(0, 12)), result.stdout);
  assert.match(result.stdout, /\.env\.example, README\.md/);
});

test("a fix to a manual page runs the manual tests, and so does the text fix after it", async () => {
  const context = await passedBump();
  const page = await readFile(path.join(context.root, WHATS_NEW_PATH), "utf8");
  const edit = await commitFix(context, {
    [WHATS_NEW_PATH]: page.replace("Intro.", "Intro, reworded."),
  });
  const first = prepare(context);
  assert.equal(first.status, 0, first.stderr);
  assert.deepEqual(await recipesRunOn(context, edit), [
    "_check-scripts",
    "_check-manual",
  ]);
  assert.equal(pushedCommit(context), edit);
  assert.match(first.stdout, /manual \(.*What's new\.md is a text edit/);

  // Judged against the last full pass, which did not see the page edit.
  const text = await commitFix(context, {
    "README.md": `${BUMPED_README}\nOne more line.\n`,
  });
  const second = prepare(context);
  assert.equal(second.status, 0, second.stderr);
  assert.deepEqual(await recipesRunOn(context, text), [
    "_check-scripts",
    "_check-manual",
  ]);
});

test("any other change runs the full suite, even beside a text fix", async () => {
  for (const file of [
    "src/lib.rs",
    "scripts/some.test.mjs",
    "docs/user-vault/New page.md",
    "frontend/.env.example",
  ]) {
    const context = await passedBump();
    const fix = await commitFix(context, {
      "README.md": `${BUMPED_README}\nOne more line.\n`,
      [file]: "// only a comment\n",
    });
    const result = prepare(context);
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(await recipesRunOn(context, fix), ["check-full"], file);
    assert.ok(
      result.stdout.includes(`full (since the full suite passed on`) &&
        result.stdout.includes(file),
      result.stdout,
    );
  }
});

test("a text fix runs the full suite when no usable pass is on record", async () => {
  const unrelated = (context) =>
    git(context.root, "commit-tree", "HEAD^{tree}", "-m", "not an ancestor");
  const cases = {
    missing: [(context) => rm(suiteMarker(context)), /holds no record/],
    unreadable: [
      (context) => writeFile(suiteMarker(context), "not json\n"),
      /holds no record/,
    ],
    "not an ancestor": [
      (context) =>
        writeFile(
          suiteMarker(context),
          JSON.stringify({ commit: unrelated(context), rust: "rustc 1.0.0" }),
        ),
      /not part of this branch/,
    ],
    "unknown commit": [
      (context) =>
        writeFile(
          suiteMarker(context),
          JSON.stringify({ commit: "a".repeat(40), rust: "rustc 1.0.0" }),
        ),
      /not part of this branch/,
    ],
  };
  for (const [name, [spoil, reason]] of Object.entries(cases)) {
    const context = await passedBump();
    await spoil(context);
    const fix = await commitFix(context, {
      "README.md": `${BUMPED_README}\nOne more line.\n`,
    });
    const result = prepare(context);
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(await recipesRunOn(context, fix), ["check-full"], name);
    assert.match(result.stdout, reason, name);
  }
});

test("a text fix runs the full suite after Rust was updated, or when its version is unknown", async () => {
  for (const STUB_RUSTC of ["1.1.0", "broken"]) {
    const context = await passedBump();
    const fix = await commitFix(context, {
      "README.md": `${BUMPED_README}\nOne more line.\n`,
    });
    const result = prepare(context, ["1.1.0"], { STUB_RUSTC });
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(await recipesRunOn(context, fix), ["check-full"]);
  }
});

test("without rustc the full suite runs and its pass is not remembered", async () => {
  const context = await fixture();
  // A PATH holding the stubs and what they and the command need, and no rustc.
  await rm(path.join(context.bin, "rustc"));
  git(context.root, "config", "commit.gpgsign", "false");
  for (const tool of ["git", "node", "sh"]) {
    const found = spawnSync("sh", ["-c", `command -v ${tool}`], {
      encoding: "utf8",
    });
    await symlink(found.stdout.trim(), path.join(context.bin, tool));
  }
  const result = prepare(context, ["1.1.0"], { PATH: context.bin });
  assert.equal(result.status, 0, result.stderr);
  assert.equal((await calls(context, "just", "check-full")).length, 1);
  assert.match(result.stdout, /This pass is not remembered/);
});

test("a failed narrowed check stops before the push", async () => {
  const context = await passedBump();
  const before = pushedCommit(context);
  await commitFix(context, {
    "README.md": `${BUMPED_README}\nOne more line.\n`,
  });
  const result = prepare(context, ["1.1.0"], {
    STUB_FAIL_RECIPE: "_check-scripts",
  });
  assertRefused(result, "just _check-scripts");
  assert.equal(pushedCommit(context), before);
});

test("a failed full run leaves the earlier pass as the one to compare with", async () => {
  const context = await passedBump();
  await commitFix(context, { "src/lib.rs": "broken\n" });
  assertRefused(
    prepare(context, ["1.1.0"], { STUB_CHECK_FULL_EXIT: "1" }),
    "just check-full",
  );
  const text = await commitFix(context, {
    "README.md": `${BUMPED_README}\nOne more line.\n`,
  });
  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(await recipesRunOn(context, text), ["check-full"]);
});

test("a push that failed after the full pass is retried without testing again", async () => {
  const context = await fixture();
  const hook = path.join(context.origin, "hooks", "pre-receive");
  await writeFile(hook, "#!/bin/sh\nexit 1\n");
  await chmod(hook, 0o755);
  assert.notEqual(prepare(context).status, 0);
  assert.equal(pushedCommit(context), "");
  await rm(hook);

  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Nothing to run/);
  assert.equal(pushedCommit(context), git(context.root, "rev-parse", "HEAD"));
  assert.equal((await calls(context, "just", "check-full")).length, 1);
});

test("a commit made while the suite runs is neither pushed nor remembered as passed", async () => {
  const context = await fixture();
  const result = prepare(context, ["1.1.0"], { STUB_COMMIT_DURING_CHECK: "1" });
  assertRefused(result, "bump branch");
  assert.match(result.stderr, /landed on .* while the checks ran/);
  assert.equal(pushedCommit(context), "");

  const again = prepare(context);
  assert.equal(again.status, 0, again.stderr);
  assert.equal((await calls(context, "just", "check-full")).length, 2);
});

test("a full pass over files that changed while it ran is not remembered", async () => {
  const context = await fixture();
  const first = prepare(context, ["1.1.0"], { STUB_EDIT_DURING_CHECK: "1" });
  assert.equal(first.status, 0, first.stderr);
  assert.match(first.stdout, /This pass is not remembered/);
  const fix = await commitFix(context, {
    "README.md": `${BUMPED_README}\nOne more line.\n`,
  });
  const result = prepare(context);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(await recipesRunOn(context, fix), ["check-full"]);
});
