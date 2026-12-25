// The dev Vault fixtures (`scripts/dev-vaults.sh`) and the index each profile
// keeps (`scripts/dev-index.mjs`), so that a reset or a switch costs no
// embedding (#976).

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { indexPlaces, seedIndex } from "./dev-index.mjs";
import { runTo } from "./dev-test-support.mjs";
import { ROOT } from "./proto-common.mjs";

function scratch(t) {
  const folder = fs.mkdtempSync(path.join(tmpdir(), "dev-vaults-test-"));
  t.after(() => {
    // The read-only fixture's folders refuse to be emptied.
    const writable = (at) => {
      fs.chmodSync(at, 0o755);
      for (const entry of fs.readdirSync(at, { withFileTypes: true })) {
        if (entry.isDirectory()) {
          writable(path.join(at, entry.name));
        }
      }
    };
    writable(folder);
    fs.rmSync(folder, { recursive: true, force: true });
  });
  return folder;
}

const provision = (profile, devDir) =>
  runTo(path.join(ROOT, "scripts", "dev-vaults.sh"), [profile, devDir]);

// Every file under a folder with a digest of its bytes, and every link with
// its target. Names are read as bytes: some fixtures' are not plain text.
function digests(folder) {
  return fs
    .readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => !entry.isDirectory())
    .map((entry) => {
      const at = path.join(entry.parentPath, entry.name);
      const content = entry.isSymbolicLink()
        ? fs.readlinkSync(at)
        : createHash("sha256").update(fs.readFileSync(at)).digest("hex");
      return `${path.relative(folder, at)} ${content}`;
    })
    .sort();
}

test("two runs of a profile write the same bytes", async (t) => {
  const [one, other] = [scratch(t), scratch(t)];
  const results = await Promise.all([
    provision("messy", one),
    provision("messy", other),
  ]);
  for (const { status, stderr } of results) {
    assert.equal(status, 0, stderr);
  }
  const first = digests(path.join(one, "vaults"));
  assert.ok(first.length > 50);
  assert.deepEqual(first, digests(path.join(other, "vaults")));

  // The case that note is for: a `.md` file no reader can take as text.
  const binary = fs.readFileSync(
    path.join(one, "vaults", "pathological", "encoding", "actually-binary.md"),
  );
  assert.equal(binary.length, 65536);
  assert.throws(() => new TextDecoder("utf-8", { fatal: true }).decode(binary));
});

test("a profile that cannot be built is refused before anything is removed", async (t) => {
  const folder = scratch(t);
  assert.equal((await provision("clean", folder)).status, 0);
  const before = digests(folder);

  const unknown = await provision("mesy", folder);
  assert.equal(unknown.status, 1);
  assert.match(unknown.stderr, /unknown profile 'mesy'/);
  assert.deepEqual(digests(folder), before);

  // `demo-vaults/` is not committed, so this half needs a checkout without it.
  const bare = scratch(t);
  fs.mkdirSync(path.join(bare, "scripts"));
  const script = path.join(bare, "scripts", "dev-vaults.sh");
  fs.copyFileSync(path.join(ROOT, "scripts", "dev-vaults.sh"), script);
  const demo = await runTo(script, ["demo", folder]);
  assert.equal(demo.status, 1);
  assert.match(demo.stderr, /no demo-vaults/);
  assert.deepEqual(digests(folder), before);
});

test("the settings file stays where it was without profiles", (t) => {
  const root = scratch(t);
  const devDir = path.join(root, ".dev");
  fs.mkdirSync(devDir);
  fs.writeFileSync(path.join(devDir, "vaults-profile"), "messy\n");
  const at = (...parts) => path.join(root, ...parts);

  assert.deepEqual(indexPlaces(devDir, root), {
    index: path.join(devDir, "cache", "messy", "hatchdoor-cache.sqlite3"),
    settings: at("data", "cache", "settings.json"),
    shared: at("data", "cache", "hatchdoor-cache.sqlite3"),
  });
  fs.writeFileSync(at(".env"), "HATCHDOOR_CACHE_DB=./elsewhere/index.sqlite3\n");
  assert.equal(indexPlaces(devDir, root).settings, at("elsewhere", "settings.json"));
  fs.writeFileSync(at(".env"), "HATCHDOOR_SETTINGS_FILE=mine.json\n");
  assert.equal(indexPlaces(devDir, root).settings, at("mine.json"));
});

test("a profile's first index is a copy of the one that holds most of its Vaults", async (t) => {
  const { DatabaseSync } = await import("node:sqlite");
  const root = scratch(t);
  const devDir = path.join(root, ".dev");
  const indexOf = (profile) =>
    path.join(devDir, "cache", profile, "hatchdoor-cache.sqlite3");
  const shared = path.join(root, "data", "cache", "hatchdoor-cache.sqlite3");
  // With `open`, as a backend that was killed leaves it: rows still in the log.
  const write = (file, pieces, secondsAgo, { model = "now", open = false } = {}) => {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    const db = new DatabaseSync(file);
    db.exec(`PRAGMA journal_mode = WAL;
      CREATE TABLE vault_chunks (vault_id TEXT);
      CREATE TABLE vault_embedding_progress (vault_id TEXT);
      CREATE TABLE metadata (key TEXT, value TEXT);
      INSERT INTO metadata VALUES ('embedder_id', '${model}')`);
    const add = db.prepare("INSERT INTO vault_chunks VALUES (?)");
    for (const [vault, count] of Object.entries(pieces)) {
      for (let i = 0; i < count; i += 1) {
        add.run(vault);
      }
    }
    if (open) {
      t.after(() => db.close());
    } else {
      db.close();
    }
    const then = new Date(Date.now() - secondsAgo * 1000);
    for (const part of open ? [file, `${file}-wal`] : [file]) {
      fs.utimesSync(part, then, then);
    }
  };
  const held = (file) => {
    const db = new DatabaseSync(file, { readOnly: true });
    try {
      return db.prepare("SELECT count(*) AS n FROM vault_chunks").get().n;
    } finally {
      db.close();
    }
  };
  const seed = (profile, vaults) =>
    seedIndex({ index: indexOf(profile), shared }, vaults);

  // Nothing to copy: the backend builds its own.
  assert.equal(await seed("clean", ["healthy"]), undefined);
  assert.equal(fs.existsSync(indexOf("clean")), false);

  // The index from before profiles held every Vault; a newer one does not.
  write(shared, { healthy: 4, pathological: 9 }, 60, { open: true });
  write(indexOf("broken"), { readonly: 3 }, 0);
  assert.equal(await seed("messy", ["healthy", "pathological", "readonly"]), shared);
  assert.equal(held(indexOf("messy")), 13);

  // Of two that hold as much, the newest, whichever is looked at last.
  write(indexOf("a"), { one: 2 }, 10);
  write(indexOf("b"), { one: 2 }, 20);
  assert.equal(await seed("c", ["one"]), indexOf("a"));

  // One from a model no longer in use loses to a smaller one.
  write(indexOf("old"), { two: 9 }, 60, { model: "before" });
  write(indexOf("new"), { two: 1 }, 10);
  assert.equal(await seed("d", ["two"]), indexOf("new"));

  // An interrupted first turn counts too.
  write(indexOf("cut"), {}, 5);
  const cut = new DatabaseSync(indexOf("cut"));
  cut.exec("INSERT INTO vault_embedding_progress VALUES ('three')");
  cut.close();
  assert.equal(await seed("e", ["three"]), indexOf("cut"));

  assert.equal(await seed("clean", ["healthy"]), indexOf("messy"));

  // One that is there is never replaced.
  assert.equal(await seed("clean", ["healthy", "pathological"]), undefined);

  // None of its Vaults anywhere, and a file that is no index: no copy, and
  // nothing left behind.
  fs.mkdirSync(path.join(devDir, "cache", "odd"));
  fs.writeFileSync(indexOf("odd"), "not a database, by any reading of it");
  assert.equal(await seed("demo", ["demo-para"]), undefined);
  assert.deepEqual(fs.readdirSync(path.dirname(indexOf("demo"))), []);
});
