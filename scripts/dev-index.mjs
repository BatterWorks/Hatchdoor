// Where the dev backend keeps its search index (#976). `_start-backend` and
// `prod-check` run it before the backend and read the two lines it prints:
// HATCHDOOR_CACHE_DB, then HATCHDOOR_SETTINGS_FILE.
//
// Each fixture profile has an index of its own under `.dev/cache/<profile>/`.
// The backend drops the index of every Vault its registry does not name, so
// with one index for all profiles a switch would throw away the embeddings
// of the profile it leaves. A profile's first index starts as a copy of the
// newest one there is, so that Vaults both profiles have are not embedded
// again.
//
// The settings file sits beside the index by default. It holds the chosen
// search model and the MCP switches, which are not a profile's, so it stays
// where it is without profiles.

import fs from "node:fs";
import path from "node:path";
import { devSetting } from "./dev-common.mjs";
import { ToolError, run } from "./proto-common.mjs";

const INDEX = "hatchdoor-cache.sqlite3";
// The backend's own default (`src/config.rs`).
const DEFAULT_INDEX = path.join("data", "cache", INDEX);

export function indexPlaces(devDir, root = process.cwd()) {
  let profile = "clean";
  try {
    profile = fs.readFileSync(path.join(devDir, "vaults-profile"), "utf8").trim();
  } catch {
    // No fixtures yet; `clean` is what `just dev-start` makes.
  }
  const shared = path.resolve(
    root,
    devSetting("HATCHDOOR_CACHE_DB", root) || DEFAULT_INDEX,
  );
  return {
    index: path.join(devDir, "cache", profile, INDEX),
    settings: path.resolve(
      root,
      devSetting("HATCHDOOR_SETTINGS_FILE", root) ||
        path.join(path.dirname(shared), "settings.json"),
    ),
    shared,
  };
}

// When an index was last written. Its latest writes may still be in the
// write-ahead log beside it.
function writtenAt(index) {
  return Math.max(
    ...[index, `${index}-wal`].map(
      (file) => fs.statSync(file, { throwIfNoEntry: false })?.mtimeMs ?? 0,
    ),
  );
}

// Give a profile with no index a copy of the newest other one. Resolves with
// the index copied, or undefined. A failure costs embedding time, nothing
// more: the backend builds the index from nothing, as it always could.
export async function seedIndex({ index, shared }) {
  if (fs.existsSync(index)) {
    return undefined;
  }
  const profiles = path.dirname(path.dirname(index));
  fs.mkdirSync(path.dirname(index), { recursive: true });
  const [newest] = [
    shared,
    ...fs.readdirSync(profiles).map((name) => path.join(profiles, name, INDEX)),
  ]
    .filter((candidate) => fs.existsSync(candidate))
    .sort((a, b) => writtenAt(b) - writtenAt(a));
  if (!newest) {
    return undefined;
  }
  const partial = `${index}.partial`;
  let source;
  try {
    // SQLite's own copy: whole, whatever a backend is writing meanwhile.
    const { DatabaseSync, backup } = await import("node:sqlite");
    fs.rmSync(partial, { force: true });
    source = new DatabaseSync(newest, { readOnly: true });
    await backup(source, partial);
    fs.renameSync(partial, index);
    return newest;
  } catch (error) {
    fs.rmSync(partial, { force: true });
    console.error(
      `could not copy ${newest} (${error.message}); this profile's index is built from nothing`,
    );
    return undefined;
  } finally {
    source?.close();
  }
}

async function main() {
  const [devDir, ...extra] = process.argv.slice(2);
  if (!devDir || extra.length) {
    throw new ToolError("usage: dev-index.mjs <dev folder>");
  }
  const places = indexPlaces(path.resolve(devDir));
  const copied = await seedIndex(places);
  if (copied) {
    console.error(`new index for this profile, copied from ${copied}`);
  }
  console.log(places.index);
  console.log(places.settings);
}

if (process.argv[1] === import.meta.filename) {
  await run(main);
}
