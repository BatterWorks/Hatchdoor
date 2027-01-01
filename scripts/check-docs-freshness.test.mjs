import assert from "node:assert/strict";
import { copyFile, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { afterEach, test } from "node:test";
import { fileURLToPath } from "node:url";

const sourceScript = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "check-docs-freshness.mjs",
);
const temporaryRepositories = [];

const MCP_NOTE = "docs/user-vault/03 Reference/MCP tools reference.md";
const UI_NOTE =
  "docs/user-vault/01 Get started/Browse and review through the Web UI.md";
const ATTACHMENTS_NOTE =
  "docs/user-vault/02 Guides/How to import and work with attachments.md";

// Every note the surfaces these tests trigger name: mcp-tools, web-ui,
// attachments, write-mutations, link-inserts, vault-shape and
// vault-lifecycle. The script refuses to print a reading list containing a file it cannot
// open, so a fixture that triggers a surface must carry that surface's whole
// note set.
const FIXTURE_NOTES = [
  MCP_NOTE,
  UI_NOTE,
  ATTACHMENTS_NOTE,
  "docs/user-vault/01 Get started/Connect your agent.md",
  "docs/user-vault/01 Get started/Search and change notes with your agent.md",
  "docs/user-vault/02 Guides/How to edit notes with the live editor.md",
  "docs/user-vault/03 Reference/Supported Markdown reference.md",
  "docs/user-vault/03 Reference/HTTP API reference.md",
  "docs/user-vault/02 Guides/How to manage multiple Vaults.md",
  "docs/user-vault/01 Get started/Connect your first Vault.md",
  "docs/user-vault/04 Concepts/Vault lifecycle states.md",
  "docs/user-vault/03 Reference/Usage report reference.md",
  "docs/user-vault/03 Reference/Settings and environment variables reference.md",
  "docs/user-vault/04 Concepts/The security model.md",
  "docs/user-vault/01 Get started/Understand where your data lives.md",
  "docs/user-vault/02 Guides/How to troubleshoot common problems.md",
  "docs/user-vault/02 Guides/How to upgrade Hatchdoor.md",
  "docs/user-vault/02 Guides/How to put Hatchdoor on the internet.md",
  "docs/user-vault/01 Get started/Install Hatchdoor with Docker Compose.md",
];

function run(root, args = []) {
  return spawnSync(
    process.execPath,
    ["scripts/check-docs-freshness.mjs", ...args],
    { cwd: root, encoding: "utf8" },
  );
}

function git(root, args) {
  const result = spawnSync("git", args, { cwd: root, encoding: "utf8" });
  assert.equal(
    result.status,
    0,
    `git ${args.join(" ")} failed: ${result.stderr}`,
  );
  return result;
}

async function write(root, file, contents = "placeholder\n") {
  const absolute = path.join(root, file);
  await mkdir(path.dirname(absolute), { recursive: true });
  await writeFile(absolute, contents);
}

// A repository whose `development` branch already holds the vault notes and a
// source tree, with HEAD on a feature branch that has changed nothing yet.
async function fixture() {
  const root = await mkdtemp(path.join(tmpdir(), "hatchdoor-docs-freshness-"));
  temporaryRepositories.push(root);

  await mkdir(path.join(root, "scripts"), { recursive: true });
  await copyFile(
    sourceScript,
    path.join(root, "scripts", "check-docs-freshness.mjs"),
  );
  await copyFile(
    path.join(path.dirname(sourceScript), "git-changes.mjs"),
    path.join(root, "scripts", "git-changes.mjs"),
  );
  await write(root, "src/mcp/tools/read.rs");
  await write(root, "src/lib.rs");
  await write(root, "frontend/src/App.tsx");
  await write(root, "CHANGELOG.md", "# Changelog\n\n## Unreleased\n");
  for (const note of FIXTURE_NOTES) {
    await write(root, note, `# ${path.basename(note, ".md")}\n`);
  }

  // Isolate from the ambient git config. Without this the suite inherits the
  // developer's global settings: commit signing fails the fixture commits on
  // any machine whose key is unavailable, and a global core.hooksPath can run
  // arbitrary hooks inside the temporary repository.
  git(root, ["init", "--initial-branch=development", "--quiet", "--template="]);
  git(root, ["config", "user.email", "test@example.com"]);
  git(root, ["config", "user.name", "Test"]);
  git(root, ["config", "commit.gpgsign", "false"]);
  git(root, ["config", "tag.gpgsign", "false"]);
  git(root, ["config", "core.hooksPath", ""]);
  git(root, ["add", "."]);
  git(root, ["commit", "--quiet", "-m", "base"]);
  git(root, ["switch", "--quiet", "-c", "feature"]);
  return root;
}

async function commit(root, message, ...paragraphs) {
  git(root, ["add", "."]);
  git(root, [
    "commit",
    "--quiet",
    "-m",
    message,
    ...paragraphs.flatMap((paragraph) => ["-m", paragraph]),
  ]);
}

for (const source of ["src/vault/sections.rs", "src/vault_read/sections.rs"]) {
  test(`${source} triggers the section contract's MCP documentation review`, async () => {
    const root = await fixture();
    await write(root, source, "// corrected section recognition\n");
    await addChangelogEntry(root);
    const result = run(root);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /Note mutation behaviour/);
    assert.ok(result.stderr.includes(MCP_NOTE));
    assert.ok(result.stderr.includes(source));
  });
}

async function addChangelogEntry(root) {
  await write(
    root,
    "CHANGELOG.md",
    "# Changelog\n\n## Unreleased\n\n### Fixed\n- Something. [#1]\n",
  );
}

afterEach(async () => {
  await Promise.all(
    temporaryRepositories
      .splice(0)
      .map((root) => rm(root, { recursive: true, force: true })),
  );
});

test("passes when no user-facing surface changed", async () => {
  const root = await fixture();
  await write(root, "src/lib.rs", "// internal refactor\n");
  await commit(root, "refactor", "Changelog: none, internal refactor");

  const result = run(root);
  assert.equal(result.status, 0);
  assert.match(result.stdout, /no user-facing surface changed/);
});

test("fails and names the notes that document a changed surface", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await commit(root, "add a tool");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /MCP tool catalogue and protocol/);
  assert.match(result.stderr, /MCP tools reference\.md {2}\(UNTOUCHED\)/);
  assert.doesNotMatch(result.stderr, /Browse and review through the Web UI/);
});

test("reports a note edited on the branch without treating it as proof", async () => {
  const root = await fixture();
  await write(root, "frontend/src/App.tsx", "// new panel\n");
  await write(
    root,
    UI_NOTE,
    "# Browse and review through the Web UI\n\nNew.\n",
  );
  await commit(root, "ui change plus docs");

  const result = run(root);
  assert.equal(result.status, 1, "an edited note is not an acknowledgement");
  assert.match(
    result.stderr,
    /Browse and review through the Web UI\.md {2}\(edited on this branch\)/,
  );
});

test("counts uncommitted working-tree changes", async () => {
  const root = await fixture();
  await write(root, "src/mcp/adapter.rs", "// uncommitted\n");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /src\/mcp\/adapter\.rs/);
});

test("--acknowledge records the review and exits zero", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await addChangelogEntry(root);
  await commit(root, "add a tool");

  const result = run(root, ["--acknowledge"]);
  assert.equal(result.status, 0);
  assert.match(result.stderr, /Acknowledged: \d+ note\(s\) reviewed/);
});

test("one change can require several surfaces' notes", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// tool\n");
  await write(root, "frontend/src/App.tsx", "// panel\n");
  await commit(root, "both");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /MCP tools reference\.md/);
  assert.match(result.stderr, /Browse and review through the Web UI\.md/);
});

// Attachment mutation lives under src/vault/write/, so it already triggered
// the note-mutation surface. What it did not do was summon the guide that
// actually documents move_attachment, rename_attachment, and delete_attachment
// (#220), which left that guide free to drift.
test("an MCP transport change names the troubleshooting guide", async () => {
  // The guide quotes the transport's status lines for a failed connection, so
  // a change to the MCP routes or the library behind them can make it wrong.
  const root = await fixture();
  await write(root, "src/mcp/routes.rs", "// a new status answer\n");
  await commit(root, "mcp transport");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /How to troubleshoot common problems\.md/);
});

test("an attachment mutation change names the attachments guide too", async () => {
  const root = await fixture();
  await write(root, "src/vault/write/attachments.rs", "// move an asset\n");
  await commit(root, "attachment mutation");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /How to import and work with attachments\.md/);
  assert.match(result.stderr, /MCP tools reference\.md/);
});

test("a link-style change names every note describing the inserts", async () => {
  const root = await fixture();
  await write(
    root,
    "frontend/src/components/note-page/linkStyle.ts",
    "// a new path form\n",
  );
  await commit(root, "link style");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Supported Markdown reference\.md/);
  assert.match(result.stderr, /How to import and work with attachments\.md/);
  assert.match(result.stderr, /How to edit notes with the live editor\.md/);
});

test("a Vault shape change names both API references", async () => {
  const root = await fixture();
  await write(root, "src/vault_management.rs", "// a new Vault field\n");
  await commit(root, "vault shape");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /HTTP API reference\.md/);
  assert.match(result.stderr, /MCP tools reference\.md/);
});

// The regression that motivated `-z`: `git status --porcelain` c-quotes any
// path containing a space, and every real note name has spaces. Parsing that
// as a bare line left the quotes attached, so a note edited but not yet
// committed — exactly the state during an acknowledgement — read as UNTOUCHED.
test("sees an uncommitted edit to a note whose path contains spaces", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await write(root, MCP_NOTE, "# MCP tools reference\n\nDocumented.\n");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(
    result.stderr,
    /MCP tools reference\.md {2}\(edited on this branch\)/,
  );
  assert.doesNotMatch(result.stderr, /"docs\/user-vault/);
});

test("matches a surface path containing spaces", async () => {
  const root = await fixture();
  await write(root, "frontend/src/panel one.tsx", "// spaced source\n");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /frontend\/src\/panel one\.tsx/);
});

test("reports a deleted source file as a changed surface", async () => {
  const root = await fixture();
  git(root, ["rm", "--quiet", "src/mcp/tools/read.rs"]);
  await commit(root, "drop a tool module");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /src\/mcp\/tools\/read\.rs/);
});

test("follows a rename to its new path and ignores the original", async () => {
  const root = await fixture();
  git(root, ["mv", "src/mcp/tools/read.rs", "src/mcp/tools/renamed.rs"]);

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /src\/mcp\/tools\/renamed\.rs/);
});

test("expands a newly untracked directory instead of collapsing it", async () => {
  const root = await fixture();
  await write(root, "src/mcp/fresh/handler.rs", "// new module\n");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /src\/mcp\/fresh\/handler\.rs/);
});

test("--base selects the ref it was given", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await commit(root, "add a tool");
  git(root, ["tag", "after-tool"]);
  await write(root, "src/lib.rs", "// internal only\n");
  await commit(root, "internal", "Changelog: none, internal only");

  const result = run(root, ["--base", "after-tool"]);
  assert.equal(result.status, 0, "only internal changes since the tag");
  assert.match(result.stdout, /since after-tool/);
});

test("rejects --base without a ref instead of silently using the default", async () => {
  const root = await fixture();

  const bare = run(root, ["--base"]);
  assert.equal(bare.status, 2);
  assert.match(bare.stderr, /--base needs a ref/);

  const swallowed = run(root, ["--base", "--acknowledge"]);
  assert.equal(swallowed.status, 2);
  assert.match(swallowed.stderr, /--base needs a ref/);
});

test("rejects an unknown argument", async () => {
  const root = await fixture();

  const result = run(root, ["--wat"]);
  assert.equal(result.status, 2);
  assert.match(result.stderr, /unknown argument --wat/);
});

test("names its base in the acknowledge hint", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await commit(root, "add a tool");
  git(root, ["tag", "start"]);
  await write(root, "src/mcp/tools/read.rs", "// more\n");
  await commit(root, "more");

  const result = run(root, ["--base", "start"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /just docs-freshness-ack 'start'/);
});

test("refuses to hand over a reading list naming a note it cannot open", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await rm(path.join(root, MCP_NOTE));
  await commit(root, "delete a documented note");

  const result = run(root);
  assert.equal(result.status, 2);
  assert.match(result.stderr, /DEAD TABLE ENTRIES/);
  assert.match(result.stderr, /MCP tools reference\.md \(missing note\)/);
});

// Guards the table against the real repository: a renamed note or a moved
// module turns a rule into one that silently guards nothing.
test("every surface path and note in the table exists in this repository", () => {
  const result = spawnSync(
    process.execPath,
    [sourceScript, "--validate-table"],
    { cwd: path.dirname(path.dirname(sourceScript)), encoding: "utf8" },
  );
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Surface table OK/);
});

test("exits 2 when the base ref does not exist", async () => {
  const root = await fixture();

  const result = run(root, ["--base", "no-such-branch"]);
  assert.equal(result.status, 2);
  assert.match(result.stderr, /no ref named no-such-branch/);
});

// The changelog half of the gate. About forty merges after v2.6.1 shipped
// without an entry because nothing asked for one.
test("refuses shipped code with no changelog entry, even with no surface", async () => {
  const root = await fixture();
  await write(root, "src/lib.rs", "// a behaviour change\n");
  await commit(root, "change");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /CHANGELOG ENTRY MISSING/);
  assert.match(result.stderr, /src\/lib\.rs/);
  assert.match(result.stderr, /Changelog: none, <reason>/);
});

test("--acknowledge does not waive a missing changelog entry", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await commit(root, "add a tool");

  const result = run(root, ["--acknowledge"]);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /CHANGELOG ENTRY MISSING/);
  assert.match(result.stderr, /does not waive it/);
});

test("counts an uncommitted changelog edit", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// a new tool\n");
  await commit(root, "add a tool");
  await addChangelogEntry(root);

  const result = run(root, ["--acknowledge"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /CHANGELOG\.md is edited on this branch/);
});

test("a Changelog trailer on a branch commit waives the entry and is reported", async () => {
  const root = await fixture();
  await write(root, "src/mcp/tools/read.rs", "// reword a doc comment\n");
  await commit(
    root,
    "reword",
    "Changelog: none, doc comment only\nCo-Authored-By: Someone <a@example.com>",
  );

  const result = run(root, ["--acknowledge"]);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stderr, /No entry, by trailer: none, doc comment only/);
});

test("a trailer committed before the branch point does not count", async () => {
  const root = await fixture();
  git(root, ["switch", "--quiet", "development"]);
  await write(root, "README.md", "readme\n");
  await commit(root, "old", "Changelog: none, an older change");
  git(root, ["switch", "--quiet", "-c", "later"]);
  await write(root, "src/lib.rs", "// a behaviour change\n");
  await commit(root, "change");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /CHANGELOG ENTRY MISSING/);
});

test("test-only changes need no changelog entry", async () => {
  const root = await fixture();
  await write(root, "src/vault/tests.rs", "// a test\n");
  await write(root, "src/vault_runtime/tests/fixtures.rs", "// a fixture\n");
  await write(root, "frontend/src/App.test.tsx", "// a test\n");
  await write(root, "frontend/src/test/setup.ts", "// test setup\n");
  await commit(root, "tests");

  const result = run(root, ["--acknowledge"]);
  assert.equal(result.status, 0, result.stderr);
  assert.doesNotMatch(result.stderr, /CHANGELOG/);
});

test("test-only changes name no surface and pass without acknowledgement", async () => {
  const root = await fixture();
  await write(root, "frontend/src/App.write-mode.test.tsx", "// a test\n");
  await write(
    root,
    "frontend/src/features/settings/SettingsPage.test.tsx",
    "// a test\n",
  );
  await write(root, "frontend/src/test/setup.ts", "// test setup\n");
  await write(root, "src/mcp/tests.rs", "// a test\n");
  await commit(root, "tests");

  const result = run(root);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /no user-facing surface changed/);
});

test("a test file beside a shipped Web UI file still names the Web UI notes", async () => {
  const root = await fixture();
  await write(root, "frontend/src/App.test.tsx", "// a test\n");
  await write(root, "frontend/src/App.tsx", "// a change\n");
  await commit(root, "ui");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(
    result.stderr,
    /Web UI \[web-ui\]\n {4}frontend\/src\/App\.tsx\n/,
  );
  assert.doesNotMatch(result.stderr, /App\.test\.tsx/);
  assert.match(result.stderr, /Browse and review through the Web UI\.md/);
});

test("a bundled manual change names the MCP tools reference", async () => {
  const root = await fixture();
  await write(root, "src/docs_bundle.rs", "// a new page name rule\n");
  await commit(root, "manual bundle");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /MCP tools reference\.md/);
});

test("the update client names the upgrade guide and trust settings", async () => {
  const root = await fixture();
  await write(root, "src/update_check.rs", "// update client\n");
  await commit(root, "update check");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /How to upgrade Hatchdoor\.md/);
  assert.match(
    result.stderr,
    /Settings and environment variables reference\.md/,
  );
});

test("a usage report change names its reference page", async () => {
  const root = await fixture();
  await write(root, "src/usage_report.rs", "// a new report field\n");
  await commit(root, "usage report");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Usage report reference\.md/);
  assert.match(result.stderr, /The security model\.md/);
});

// #1034: who can sign in is a promise of the security page.
test("a change to people and access names the security model", async () => {
  for (const file of ["src/people/mod.rs", "src/arrival.rs", "src/door.rs"]) {
    const root = await fixture();
    await write(root, file, "// a new rule\n");
    await commit(root, "people");

    const result = run(root);
    assert.equal(result.status, 1, file);
    assert.match(result.stderr, /The security model\.md/, file);
  }
});

// #1054: the recipes quote the page and the headers it goes by.
test("a change to how a visitor is seen names the proxy recipes", async () => {
  for (const file of [
    "src/arrival.rs",
    "src/door.rs",
    "frontend/src/features/security/HowPeopleReach.tsx",
    "frontend/src/features/security/words.ts",
    "frontend/src/features/signing-in/HttpsNeededPage.tsx",
  ]) {
    const root = await fixture();
    // The page in Settings has two guides of its own beside the recipes.
    for (const guide of [
      "How to add people and choose admins",
      "How to get back in when you are locked out",
    ]) {
      await write(root, `docs/user-vault/02 Guides/${guide}.md`);
    }
    await commit(root, "guides");
    await write(root, file, "// a new rule\n");
    await commit(root, "arrival");

    const result = run(root);
    assert.equal(result.status, 1, file);
    assert.match(result.stderr, /How to put Hatchdoor on the internet\.md/, file);
  }
});

test("a change to managing people names its guides", async () => {
  const guide =
    "docs/user-vault/02 Guides/How to add people and choose admins.md";
  const wayBack =
    "docs/user-vault/02 Guides/How to get back in when you are locked out.md";
  for (const file of [
    "src/people/getting_back_in.rs",
    "src/people/managing.rs",
    "src/people/groups.rs",
    "src/handlers/groups.rs",
    "src/people/rules.rs",
    "src/people/security.rs",
    "src/handlers/security.rs",
    "frontend/src/features/people/PersonPage.tsx",
    "frontend/src/features/security/SecurityPage.tsx",
  ]) {
    const root = await fixture();
    git(root, ["switch", "--quiet", "development"]);
    await write(root, guide);
    await write(root, wayBack);
    await commit(root, "guide");
    git(root, ["switch", "--quiet", "-c", "people"]);
    await write(root, file, "// a new action\n");
    await commit(root, "people");

    const result = run(root);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /How to add people and choose admins\.md/);
    assert.match(result.stderr, /How to get back in when you are locked out\.md/);
  }
});

test("a change to what a public demo hides names the pages that promise it", async () => {
  const pages = [
    "docs/user-vault/02 Guides/How to set up a public demo.md",
    "docs/user-vault/04 Concepts/The security model.md",
    "docs/user-vault/03 Reference/HTTP API reference.md",
    "docs/user-vault/03 Reference/Settings and environment variables reference.md",
  ];
  for (const file of [
    "src/demo_answers.rs",
    "src/people/demo_person.rs",
    "src/people/was_public.rs",
    "src/vault_management/public_demo.rs",
    "frontend/src/features/public-demo/PublicDemoPage.tsx",
  ]) {
    const root = await fixture();
    git(root, ["switch", "--quiet", "development"]);
    for (const page of pages) {
      await write(root, page);
    }
    await commit(root, "pages");
    git(root, ["switch", "--quiet", "-c", "demo"]);
    await write(root, file, "// shows more\n");
    await commit(root, "demo");

    const result = run(root);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /How to set up a public demo\.md/, file);
    assert.match(result.stderr, /The security model\.md/, file);
    assert.match(result.stderr, /HTTP API reference\.md/, file);
    assert.match(result.stderr, /Settings and environment variables/, file);
  }
});

test("a change to who can open a Vault names the guide on sharing", async () => {
  const guide = "docs/user-vault/02 Guides/How to share a Vault.md";
  for (const file of [
    "src/people/vault_access.rs",
    "frontend/src/features/vault-access/ShareVault.tsx",
  ]) {
    const root = await fixture();
    git(root, ["switch", "--quiet", "development"]);
    await write(root, guide);
    await commit(root, "guide");
    git(root, ["switch", "--quiet", "-c", "sharing"]);
    await write(root, file, "// a new level\n");
    await commit(root, "sharing");

    const result = run(root);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /How to share a Vault\.md/);
  }
});

test("a change to the outside sign-in service names its guide", async () => {
  const guides = [
    "docs/user-vault/02 Guides/How to connect a sign-in service.md",
    // The rest of the Security page's own reading list.
    "docs/user-vault/02 Guides/How to add people and choose admins.md",
    "docs/user-vault/02 Guides/How to get back in when you are locked out.md",
  ];
  for (const file of [
    "src/people/service_sign_out.rs",
    "src/people/tie.rs",
    "src/handlers/sign_in_service.rs",
    "frontend/src/features/security/SignInService.tsx",
    "frontend/src/features/signing-in/OwnService.tsx",
  ]) {
    const root = await fixture();
    git(root, ["switch", "--quiet", "development"]);
    for (const guide of guides) await write(root, guide);
    await commit(root, "guides");
    git(root, ["switch", "--quiet", "-c", "service"]);
    await write(root, file, "// a new word\n");
    await commit(root, "service");

    const result = run(root);
    assert.equal(result.status, 1);
    assert.match(result.stderr, /How to connect a sign-in service\.md/);
  }
});

test("a change to home folders names where data lives and the pages that set them up", async () => {
  const pages = [
    "01 Get started/Install Hatchdoor with Docker Compose.md",
    "01 Get started/Understand where your data lives.md",
    "02 Guides/How to add people and choose admins.md",
    "02 Guides/How to manage multiple Vaults.md",
    "03 Reference/Settings and environment variables reference.md",
  ];
  for (const file of [
    "src/home_folders.rs",
    "src/folder_move.rs",
    "src/vault_management/removed_and_given.rs",
    "src/handlers/removed_vaults.rs",
  ]) {
    const root = await fixture();
    git(root, ["switch", "--quiet", "development"]);
    for (const page of pages) {
      await write(root, `docs/user-vault/${page}`);
    }
    await commit(root, "pages");
    git(root, ["switch", "--quiet", "-c", "homes"]);
    await write(root, file, "// a new rule\n");
    await commit(root, "homes");

    const result = run(root);
    assert.equal(result.status, 1);
    for (const page of pages) {
      assert.ok(result.stderr.includes(page), `${file} names ${page}`);
    }
  }
});

// #486: the Docker Hub overview is published from this repository and repeats
// the install steps, so whatever can outdate them must name it. It is the one
// reading-list entry outside docs/user-vault.
const DOCKER_HUB_OVERVIEW = "docs/maintenance/docker-hub/overview.md";
const INSTALL_GUIDE =
  "docs/user-vault/01 Get started/Install Hatchdoor with Docker Compose.md";
const DEPLOY_GUIDE =
  "docs/user-vault/02 Guides/How to deploy Hatchdoor with an agent.md";
const SMOKE_INSTALL_SCRIPT = "scripts/smoke-install.sh";

async function deploymentFixture() {
  const root = await fixture();
  git(root, ["switch", "--quiet", "development"]);
  await write(root, "docker-compose.yml");
  await write(root, DOCKER_HUB_OVERVIEW);
  await write(root, "README.md");
  await write(root, SMOKE_INSTALL_SCRIPT);
  for (const note of [
    INSTALL_GUIDE,
    DEPLOY_GUIDE,
    "docs/user-vault/01 Get started/Understand where your data lives.md",
  ]) {
    await write(root, note);
  }
  await commit(root, "deployment files");
  git(root, ["switch", "--quiet", "-c", "deployment"]);
  return root;
}

test("a Compose file change names the Docker Hub overview", async () => {
  const root = await deploymentFixture();
  await write(root, "docker-compose.yml", "services: {}\n");
  await addChangelogEntry(root);
  await commit(root, "change a mount");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Install Hatchdoor with Docker Compose\.md/);
  assert.match(
    result.stderr,
    /docs\/maintenance\/docker-hub\/overview\.md {2}\(UNTOUCHED\)/,
  );
});

test("an install guide edit names the Docker Hub overview", async () => {
  const root = await deploymentFixture();
  await write(root, INSTALL_GUIDE, "# A new first step\n");
  await addChangelogEntry(root);
  await commit(root, "reword the install guide");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(
    result.stderr,
    /docs\/maintenance\/docker-hub\/overview\.md {2}\(UNTOUCHED\)/,
  );
});

test("reports the Docker Hub overview as edited when the branch changed it", async () => {
  const root = await deploymentFixture();
  await write(root, INSTALL_GUIDE, "# A new first step\n");
  await write(root, DOCKER_HUB_OVERVIEW, "# The same new step\n");
  await addChangelogEntry(root);
  await commit(root, "reword both");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(
    result.stderr,
    /docker-hub\/overview\.md {2}\(edited on this branch\)/,
  );
});

// #569: the smoke script is a hand-written copy of the install steps, so a
// change to either side names the other.
test("a README edit names the smoke script", async () => {
  const root = await deploymentFixture();
  await write(root, "README.md", "# A new Quick Start step\n");
  await commit(root, "reword the quick start");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[install-smoke-script\]/);
  assert.match(result.stderr, /scripts\/smoke-install\.sh {2}\(UNTOUCHED\)/);
});

test("a deploy guide edit names the smoke script", async () => {
  const root = await deploymentFixture();
  await write(root, DEPLOY_GUIDE, "# A new API step\n");
  await addChangelogEntry(root);
  await commit(root, "reword the deploy guide");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /scripts\/smoke-install\.sh {2}\(UNTOUCHED\)/);
});

test("a smoke script edit names the README and both install guides", async () => {
  const root = await deploymentFixture();
  await write(root, SMOKE_INSTALL_SCRIPT, "# a new step\n");
  await commit(root, "add a smoke step");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /\[install-smoke-docs\]/);
  assert.match(result.stderr, /README\.md {2}\(UNTOUCHED\)/);
  assert.ok(result.stderr.includes(INSTALL_GUIDE));
  assert.ok(result.stderr.includes(DEPLOY_GUIDE));
});

// The manual ships inside the binary (ADR-38), so editing a page changes
// what an install serves.
test("a manual page edit needs a changelog entry", async () => {
  const root = await fixture();
  await write(root, UI_NOTE, "# Browse and review through the Web UI\nNew.\n");
  await commit(root, "manual");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /CHANGELOG ENTRY MISSING/);
  assert.match(result.stderr, /Browse and review through the Web UI\.md/);
});

test("a dependency change needs a changelog entry", async () => {
  const root = await fixture();
  await write(root, "Cargo.toml", "[package]\n");
  await commit(root, "bump");

  const result = run(root);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Cargo\.toml/);
  assert.match(result.stderr, /CHANGELOG ENTRY MISSING/);
});

// A lockfile-only update changes what is compiled into the binary or bundled
// into the web app (#891).
for (const lockfile of ["Cargo.lock", "frontend/package-lock.json"]) {
  test(`a change to ${lockfile} alone needs a changelog entry`, async () => {
    const root = await fixture();
    await write(root, lockfile, "updated\n");
    await commit(root, "bump");

    const refused = run(root);
    assert.equal(refused.status, 1);
    assert.match(refused.stderr, /CHANGELOG ENTRY MISSING/);
    assert.ok(refused.stderr.includes(lockfile));

    await addChangelogEntry(root);
    const passed = run(root);
    assert.equal(passed.status, 0, passed.stderr);
  });

  test(`a Changelog trailer waives the entry for ${lockfile}`, async () => {
    const root = await fixture();
    await write(root, lockfile, "updated\n");
    await commit(root, "bump");
    assert.equal(run(root).status, 1);

    await write(root, lockfile, "updated again\n");
    await commit(root, "bump again", "Changelog: none, test dependency only");
    const result = run(root);
    assert.equal(result.status, 0, result.stderr);
  });
}
