// `just dev-clean`, and the size warning of `just dev-start` (#976).
//
// The build folder is this checkout's own, shared by its worktrees, unless
// `CARGO_TARGET_DIR` names one elsewhere, which other Rust projects may
// share. The checkout's own folder is emptied. In any other, only the output
// of this workspace's packages goes.
//
// `cargo clean --package` is not enough there. It finds a target's incremental
// files, and the copy Cargo puts at the top of the profile folder, by the
// target's name, whichever package they belong to, so `eval` here takes the
// files of a neighbour's `eval` too. This finds the same files itself, and
// leaves those whose name a neighbour also uses.

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { ToolError, run } from "./proto-common.mjs";

const USAGE =
  "usage: dev-clean.mjs clean <checkout>...\n" +
  "       dev-clean.mjs size-warning <gigabytes> <checkout>...";

// Whether the build folder lies inside one of the checkouts, links followed.
export function isOwnFolder(target, checkouts) {
  const real = fs.realpathSync(target);
  return checkouts.some((checkout) =>
    real.startsWith(fs.realpathSync(checkout) + path.sep),
  );
}

function entries(folder) {
  try {
    return fs.readdirSync(folder);
  } catch {
    return [];
  }
}

function cargo(args) {
  const result = spawnSync("cargo", args, {
    encoding: "utf8",
    maxBuffer: 1024 ** 3,
  });
  if (result.status !== 0) {
    throw new ToolError(
      `cargo ${args.join(" ")} failed: ${result.stderr || result.error?.message}`,
    );
  }
  return result;
}

// How an older Cargo ends a package's folder name; a newer one has a folder
// for the package and one for each hash inside it.
const PACKAGE_HASH = /-[0-9a-f]{16}$/;

// Cargo writes a target's name with `-` in some file names and `_` in others.
const plain = (name) => name.replaceAll("-", "_");

// This workspace's packages, and the names of all their targets.
function workspace() {
  const { packages } = JSON.parse(
    cargo(["metadata", "--no-deps", "--format-version", "1"]).stdout,
  );
  return {
    packages: packages.map(({ name }) => name),
    targets: new Set(
      packages.flatMap((each) => each.targets.map(({ name }) => plain(name))),
    ),
  };
}

// Every `<profile>` and `<triple>/<profile>` folder of the build folder.
function profileFolders(target) {
  return [target, ...entries(target).map((name) => path.join(target, name))]
    .flatMap((parent) => entries(parent).map((name) => path.join(parent, name)))
    .filter(
      (folder) =>
        fs.existsSync(path.join(folder, "build")) ||
        fs.existsSync(path.join(folder, ".fingerprint")),
    );
}

// Our target names that another package in the folder uses too. A
// fingerprint file is named after the kind of target and then the target, as
// in `test-integration-test-api`. They lie in
// `build/<package>/<hash>/fingerprint/`, or in `.fingerprint/<package>-<hash>/`
// for a neighbour that builds with an older Cargo.
function contestedNames(target, { packages, targets }) {
  const contested = new Set();
  const read = (folder) => {
    for (const file of entries(folder)) {
      const stem = plain(file.replace(/\.json$/, ""));
      for (const name of targets) {
        if (stem.endsWith(`_${name}`)) {
          contested.add(name);
        }
      }
    }
  };
  for (const profile of profileFolders(target)) {
    const build = path.join(profile, "build");
    for (const name of entries(build)) {
      if (!packages.includes(name)) {
        for (const hash of entries(path.join(build, name))) {
          read(path.join(build, name, hash, "fingerprint"));
        }
      }
    }
    const older = path.join(profile, ".fingerprint");
    for (const name of entries(older)) {
      if (!packages.includes(name.replace(PACKAGE_HASH, ""))) {
        read(path.join(older, name));
      }
    }
  }
  return contested;
}

// The places in a profile folder where Cargo names a file after its target
// alone, and how. A crate name holds no `-`, so what follows one is a hash;
// the copies at the top carry the target's own name and nothing more.
const HASHED = /^([^-.]+)-[0-9a-z]+(\.|$)/;
const COPY = /^([^.]+)(\.|$)/;
const NAMED_AFTER_TARGET = {
  incremental: HASHED,
  deps: HASHED,
  examples: /^([^.]+?)(-[0-9a-f]{16})?(\.|$)/,
  "": COPY,
};

// The one of our target names a file is named after, if any: `libeval.rlib`,
// `eval.d` and `eval-2m6haexvavmq4` are all `eval`.
function targetOf(file, pattern, targets) {
  const name = plain(pattern.exec(file)?.[1] ?? "");
  return [name, name.replace(/^lib/, "")].find((each) => targets.has(each));
}

// Remove this workspace's output from a folder it shares. Returns how much
// went, and what stayed because a neighbour uses its name too.
export function cleanShared(target) {
  const ours = workspace();
  const contested = contestedNames(target, ours);
  const removed = [];
  const left = [];
  for (const profile of profileFolders(target)) {
    for (const folder of ["build", ".fingerprint"]) {
      for (const name of entries(path.join(profile, folder))) {
        if (ours.packages.includes(name.replace(PACKAGE_HASH, ""))) {
          removed.push(path.join(profile, folder, name));
        }
      }
    }
    for (const [folder, pattern] of Object.entries(NAMED_AFTER_TARGET)) {
      for (const file of entries(path.join(profile, folder))) {
        const name = targetOf(file, pattern, ours.targets);
        if (name) {
          const at = path.join(profile, folder, file);
          (contested.has(name) ? left : removed).push(at);
        }
      }
    }
  }
  for (const at of removed) {
    fs.rmSync(at, { recursive: true, force: true });
  }
  return {
    removed: removed.length,
    left: left.map((at) => path.relative(target, at)).sort(),
  };
}

function clean(target, checkouts) {
  if (isOwnFolder(target, checkouts)) {
    process.stdout.write(cargo(["clean"]).stderr);
    return;
  }
  const { removed, left } = cleanShared(target);
  console.log(
    `${target} is outside this checkout, so other projects may share it: ` +
      `removed Hatchdoor's own output (${removed} folders and files) and left the rest`,
  );
  if (left.length) {
    console.log(
      `left too, because another project there uses the same name or a longer one ending in it:\n  ${left.join("\n  ")}`,
    );
  }
}

// `du` as before: Node has nothing as fast for a folder this size.
function sizeWarning(target, limit, checkouts) {
  const { stdout } = spawnSync("du", ["-sk", target], { encoding: "utf8" });
  const size = Math.floor(Number.parseInt(stdout, 10) / 1024 / 1024);
  if (!(size >= limit)) {
    return;
  }
  console.error(
    `warning: ${target} is ${size}G (>= ${limit}G) - ` +
      (isOwnFolder(target, checkouts)
        ? "run 'just dev-clean' to reclaim space"
        : "it is outside this checkout, so what fills it may be other projects' output, to be cleaned from those projects"),
  );
}

async function main() {
  const [command, ...args] = process.argv.slice(2);
  const limit = command === "size-warning" ? Number(args.shift()) : 0;
  if (
    !["clean", "size-warning"].includes(command) ||
    !Number.isFinite(limit) ||
    args.length === 0 ||
    !process.env.CARGO_TARGET_DIR
  ) {
    throw new ToolError(USAGE);
  }
  const target = path.resolve(process.env.CARGO_TARGET_DIR);
  if (!fs.existsSync(target)) {
    return;
  }
  if (command === "clean") {
    clean(target, args);
  } else {
    sizeWarning(target, limit, args);
  }
}

if (process.argv[1] === import.meta.filename) {
  await run(main);
}
