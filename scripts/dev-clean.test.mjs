// `just dev-clean` and the size warning (#976), against real Cargo builds of
// two small projects that share a build folder.

import assert from "node:assert/strict";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { isOwnFolder } from "./dev-clean.mjs";
import { runTo } from "./dev-test-support.mjs";
import { ROOT } from "./proto-common.mjs";

const SCRIPT = path.join(ROOT, "scripts", "dev-clean.mjs");

function scratch(t) {
  const folder = fs.realpathSync(
    fs.mkdtempSync(path.join(tmpdir(), "dev-clean-test-")),
  );
  t.after(() => fs.rmSync(folder, { recursive: true, force: true }));
  return folder;
}

function write(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
}

// A package with a library, a binary of its own name, and a binary and a test
// with names any project may use.
function project(root, name) {
  write(
    path.join(root, "Cargo.toml"),
    `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2024"\n\n[workspace]\n`,
  );
  write(path.join(root, "src", "lib.rs"), "pub fn one() {}\n");
  write(path.join(root, "src", "main.rs"), "fn main() {}\n");
  write(path.join(root, "src", "bin", `${name}-only.rs`), "fn main() {}\n");
  write(path.join(root, "src", "bin", "eval.rs"), "fn main() {}\n");
  write(path.join(root, "tests", "api.rs"), "#[test]\nfn one() {}\n");
  return root;
}

async function cargo(cwd, target, ...args) {
  const env = { CARGO_TARGET_DIR: target, CARGO_INCREMENTAL: undefined };
  const result = await runTo("cargo", [...args, "--offline"], { cwd, env });
  assert.equal(result.status, 0, result.stderr);
}

async function build(cwd, target) {
  await cargo(cwd, target, "test", "--no-run");
  await cargo(cwd, target, "build", "--release");
}

const clean = (cwd, target, checkout = cwd) =>
  runTo(process.execPath, [SCRIPT, "clean", checkout], {
    cwd,
    env: { CARGO_TARGET_DIR: target },
  });

const listing = (folder) =>
  fs.readdirSync(folder, { recursive: true }).map(String).sort();

test("a shared folder keeps every file of a neighbour, one with our target names included", async (t) => {
  const root = scratch(t);
  const shared = path.join(root, "shared");
  const ours = project(path.join(root, "ours"), "ours");
  const neighbour = project(path.join(root, "neighbour"), "neighbour");
  await build(neighbour, shared);
  const theirs = listing(shared);
  await build(ours, shared);

  const result = await clean(ours, shared);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /other projects may share it: removed/);
  assert.match(result.stdout, /ending in it:\n(.*\n)*.*incremental\/api-/);

  const after = listing(shared);
  assert.deepEqual(
    theirs.filter((file) => !after.includes(file)),
    [],
    "every file that was there before we built is there",
  );
  assert.deepEqual(
    after.filter((file) => /(^|\/)(lib)?ours([-_.]|\/|$)/.test(file)),
    [],
    "nothing named after our package is left",
  );
  assert.equal(after.includes("debug/build/ours"), false);
  assert.equal(after.includes("release/build/ours"), false);
  // The neighbour's next build finds all of it current.
  const again = await runTo("cargo", ["test", "--no-run", "--offline"], {
    cwd: neighbour,
    env: { CARGO_TARGET_DIR: shared },
  });
  assert.doesNotMatch(again.stderr, /Compiling/);
});

test("names no neighbour uses go completely", async (t) => {
  const root = scratch(t);
  const shared = path.join(root, "shared");
  const ours = project(path.join(root, "ours"), "ours");
  // `eval-more` is a name of its own, not `eval` with a hash.
  const theirs = ["neighbour", "eval-more", "incremental/eval_more-0neighbour000"]
    .map((file) => path.join(shared, "debug", file));
  for (const file of theirs) {
    write(file, "another project's");
  }
  await build(ours, shared);
  const result = await clean(ours, shared);
  assert.equal(result.status, 0, result.stderr);
  assert.doesNotMatch(result.stdout, /left too/);
  assert.deepEqual(
    listing(shared).filter((file) => /ours|eval\b(?!-more)|api/.test(file)),
    [],
  );
  assert.deepEqual(
    theirs.filter((file) => !fs.existsSync(file)),
    [],
  );
});

test("a neighbour built by an older Cargo is known by its fingerprints too", async (t) => {
  const root = scratch(t);
  const shared = path.join(root, "shared");
  const ours = project(path.join(root, "ours"), "ours");
  await build(ours, shared);
  const theirs = [
    "debug/.fingerprint/neighbour-0123456789abcdef/test-integration-test-api",
    "debug/incremental/api-0neighbour000",
    "debug/deps/api-0123456789abcdef",
  ].map((file) => path.join(shared, file));
  for (const file of theirs) {
    write(file, "another project's");
  }
  assert.equal((await clean(ours, shared)).status, 0);
  assert.deepEqual(
    theirs.filter((file) => !fs.existsSync(file)),
    [],
  );
});

test("the checkout's own folder is emptied", async (t) => {
  const root = scratch(t);
  const ours = project(path.join(root, "ours"), "ours");
  const target = path.join(ours, "target");
  // As `_prepare-cargo` leaves it before the first build.
  fs.mkdirSync(path.join(target, "tmp"), { recursive: true });
  await cargo(ours, target, "build");
  const result = await clean(ours, target);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(fs.existsSync(target), false);
});

test("a folder is the checkout's own only when it really lies in it", (t) => {
  const root = scratch(t);
  for (const name of ["checkout/target", "checkout-2", "shared"]) {
    fs.mkdirSync(path.join(root, name), { recursive: true });
  }
  fs.symlinkSync(path.join(root, "shared"), path.join(root, "checkout", "link"));
  const own = (name) =>
    isOwnFolder(path.join(root, name), [path.join(root, "checkout")]);
  assert.equal(own("checkout/target"), true);
  assert.equal(own("checkout-2"), false);
  assert.equal(own("checkout/link"), false);
  assert.equal(own("checkout"), false);
});

test("the size warning recommends dev-clean only for the checkout's own folder", async (t) => {
  const root = scratch(t);
  const warning = async (target) => {
    fs.mkdirSync(path.join(root, target), { recursive: true });
    const result = await runTo(
      process.execPath,
      [SCRIPT, "size-warning", "0", path.join(root, "checkout")],
      { env: { CARGO_TARGET_DIR: path.join(root, target) } },
    );
    assert.equal(result.status, 0, result.stderr);
    return result.stderr;
  };
  assert.match(await warning("checkout/target"), /run 'just dev-clean'/);
  const shared = await warning("shared");
  assert.match(shared, /outside this checkout/);
  assert.doesNotMatch(shared, /just dev-clean/);
});
