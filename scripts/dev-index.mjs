// Where the dev backend keeps its search index (#976). `_start-backend` and
// `prod-check` run it before the backend and read the two lines it prints:
// HATCHDOOR_CACHE_DB, then HATCHDOOR_SETTINGS_FILE.
//
// Each fixture profile has an index of its own under `.dev/cache/<profile>/`.
// The backend drops the index of every Vault its registry does not name, so
// with one index for all profiles a switch would throw away the embeddings
// of the profile it leaves. A profile's first index starts as a copy of the
// one that holds most of its Vaults, so that those are not embedded again.
//
// The settings file sits beside the index by default. It holds what Settings
// saves, the MCP switches among it, which is not a profile's, so it stays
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

// The Vaults the fixtures' registry names.
function registeredVaults(devDir) {
  try {
    const registry = path.join(devDir, "state", "vaults.json");
    return Object.keys(JSON.parse(fs.readFileSync(registry, "utf8")).vaults);
  } catch {
    return [];
  }
}

// How many pieces of those Vaults' notes an index holds (`vault_chunks`, the
// table of `src/cache/`). None when the file is no index, or one from before
// that table.
function piecesHeld({ DatabaseSync }, index, vaults) {
  let db;
  try {
    db = new DatabaseSync(index, { readOnly: true });
    const count = db.prepare(
      "SELECT count(*) AS pieces FROM vault_chunks WHERE vault_id = ?",
    );
    return vaults.reduce((sum, vault) => sum + count.get(vault).pieces, 0);
  } catch {
    return 0;
  } finally {
    db?.close();
  }
}

// Give a profile with no index a copy of the one that holds most of its
// Vaults, the newest of several. Resolves with the index copied, or
// undefined. A failure costs embedding time, nothing more: the backend builds
// the index from nothing, as it always could.
export async function seedIndex({ index, shared }, vaults) {
  if (fs.existsSync(index)) {
    return undefined;
  }
  const profiles = path.dirname(path.dirname(index));
  fs.mkdirSync(path.dirname(index), { recursive: true });
  const partial = `${index}.partial`;
  let source;
  try {
    const sqlite = await import("node:sqlite");
    const [best] = [
      shared,
      ...fs.readdirSync(profiles).map((name) => path.join(profiles, name, INDEX)),
    ]
      .filter((file) => fs.existsSync(file))
      .map((file) => ({
        file,
        pieces: piecesHeld(sqlite, file, vaults),
        written: writtenAt(file),
      }))
      .filter(({ pieces }) => pieces > 0)
      .sort((a, b) => b.pieces - a.pieces || b.written - a.written);
    if (!best) {
      return undefined;
    }
    // SQLite's own copy: whole, whatever a backend is writing meanwhile.
    fs.rmSync(partial, { force: true });
    source = new sqlite.DatabaseSync(best.file, { readOnly: true });
    await sqlite.backup(source, partial);
    fs.renameSync(partial, index);
    return best.file;
  } catch (error) {
    fs.rmSync(partial, { force: true });
    console.error(
      `could not copy an index (${error.message}); this profile's is built from nothing`,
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
  const vaults = registeredVaults(path.resolve(devDir));
  const copied = await seedIndex(places, vaults);
  if (copied) {
    console.error(`new index for this profile, copied from ${copied}`);
  }
  console.log(places.index);
  console.log(places.settings);
}

if (process.argv[1] === import.meta.filename) {
  await run(main);
}
