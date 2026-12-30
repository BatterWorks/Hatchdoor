// `just dev-stop-backend` and the stop half of `just dev-restart-backend`
// (#616), and what `just dev-vaults` and `just dev-vaults-reset` do to a
// running backend (#976), run as the real recipes against stand-in processes: the justfile's
// own variables point them at a scratch directory and at free ports.

import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { freePort, runTo } from "./dev-test-support.mjs";
import { ROOT } from "./proto-common.mjs";

// A stand-in for one half of the dev server: it listens on a port and keeps
// a child, as `cargo run` keeps the binary, in a process group of its own.
const STAND_IN = `
const http = require("node:http");
const { spawn } = require("node:child_process");
const [port, stubborn] = process.argv.slice(2);
const child = spawn(process.execPath, ["-e", stubborn ? "process.on('SIGTERM', () => {}); setInterval(() => {}, 1000)" : "setInterval(() => {}, 1000)"], { stdio: "ignore" });
if (stubborn) process.on("SIGTERM", () => {});
http.createServer((_, response) => response.end("ok")).listen(Number(port), "127.0.0.1", () => console.log("up " + child.pid));
`;

async function standIn(folder, name, port, { stubborn = false, cwd } = {}) {
  const script = path.join(folder, "stand-in.cjs");
  fs.writeFileSync(script, STAND_IN);
  const child = spawn(
    process.execPath,
    [script, String(port), ...(stubborn ? ["stubborn"] : [])],
    { cwd, detached: true, stdio: ["ignore", "pipe", "ignore"] },
  );
  const exited = new Promise((resolve) => child.on("exit", resolve));
  const line = await new Promise((resolve) =>
    child.stdout.once("data", (chunk) => resolve(String(chunk))),
  );
  fs.writeFileSync(path.join(folder, `${name}.pid`), String(child.pid));
  return { pid: child.pid, childPid: Number(line.split(" ")[1]), exited };
}

// Whether the process still runs. One that has ended stays in the process
// table until its parent collects it, and still takes a signal there. A killed
// child whose parent died with it waits for the machine's first process, which
// in a cloud session takes nearly two seconds (#975).
function alive(pid) {
  const { status, stdout, stderr, error } = spawnSync(
    "ps",
    ["-o", "stat=", "-p", String(pid)],
    { encoding: "utf8" },
  );
  if (error) throw error;
  // Without the process, `ps` says nothing and exits 1.
  assert.ok(status === 0 || (status === 1 && !stderr), `ps failed: ${stderr}`);
  return status === 0 && !stdout.trim().startsWith("Z");
}

// The kill is sent, not awaited, so the process may need a moment to end.
async function gone(pid) {
  for (let attempt = 0; attempt < 100 && alive(pid); attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  return !alive(pid);
}

async function answers(port) {
  try {
    return (await fetch(`http://127.0.0.1:${port}/`)).ok;
  } catch {
    return false;
  }
}

async function scene(t) {
  const folder = fs.mkdtempSync(path.join(tmpdir(), "dev-backend-test-"));
  const ports = { backend: await freePort(), frontend: await freePort() };
  const started = [];
  t.after(() => {
    for (const { pid } of started) {
      try {
        process.kill(-pid, "SIGKILL");
      } catch {
        // Already gone, as it should be.
      }
    }
    fs.rmSync(folder, { recursive: true, force: true });
  });
  return {
    folder,
    ports,
    async start(name, options) {
      const process = await standIn(folder, name, ports[name], options);
      started.push(process);
      return process;
    },
    just: (...recipe) =>
      runTo("just", [
        "--justfile",
        path.join(ROOT, "justfile"),
        "--set",
        "dev_dir",
        folder,
        "--set",
        "backend_port",
        String(ports.backend),
        "--set",
        "frontend_port",
        String(ports.frontend),
        "--set",
        "backend_command",
        `${process.execPath} ${path.join(folder, "backend.cjs")}`,
        // Nothing to measure, so `dev-status` prints the two halves alone.
        "--set",
        "cargo_target_dir",
        path.join(folder, "no-target"),
        ...recipe,
      ]),
  };
}

test("dev-stop-backend stops the backend's whole group and leaves the frontend", async (t) => {
  const { folder, ports, start, just } = await scene(t);
  const backend = await start("backend");
  const frontend = await start("frontend");

  const before = await just("dev-status");
  assert.match(before.stdout, /^backend: running \(pid \d+/m);
  assert.match(before.stdout, /^frontend: running/m);

  const stop = await just("dev-stop-backend");
  assert.equal(stop.status, 0, stop.stderr);
  assert.match(stop.stdout, /backend stopped/);
  await backend.exited;

  assert.equal(alive(backend.pid), false);
  assert.equal(await gone(backend.childPid), true, "the child went with it");
  assert.equal(await answers(ports.backend), false, "nothing is left on the port");
  assert.equal(fs.existsSync(path.join(folder, "backend.pid")), false);
  assert.equal(alive(frontend.pid), true);
  assert.equal(await answers(ports.frontend), true);

  const after = await just("dev-status");
  assert.match(after.stdout, /^backend: not running$/m);
  assert.match(after.stdout, /^frontend: running/m);

  // Stopping what is already stopped is not an error.
  assert.equal((await just("dev-stop-backend")).status, 0);
});

test("a backend that ignores TERM is killed, and dev-status still tells the truth", async (t) => {
  const { folder, ports, start, just } = await scene(t);
  const backend = await start("backend", { stubborn: true });

  const stop = await just("dev-stop-backend");
  assert.equal(stop.status, 0, stop.stderr);
  assert.match(stop.stdout, /ignored TERM for five seconds, killing it/);
  await backend.exited;

  assert.equal(alive(backend.pid), false);
  assert.equal(await gone(backend.childPid), true);
  assert.equal(await answers(ports.backend), false);
  assert.equal(fs.existsSync(path.join(folder, "backend.pid")), false);
  assert.match((await just("dev-status")).stdout, /^backend: not running$/m);
});

test("a server started by hand on the backend port is stopped too", async (t) => {
  const { folder, ports, start, just } = await scene(t);
  const stray = await start("backend");
  // Untracked: on the port, with no pid file to find it by.
  fs.rmSync(path.join(folder, "backend.pid"));

  assert.equal((await just("dev-stop-backend")).status, 0);
  await stray.exited;
  assert.equal(await answers(ports.backend), false);
});

test("dev-restart-backend refuses without dev Vaults, before it stops or starts anything", async (t) => {
  const { folder, ports, start, just } = await scene(t);
  const backend = await start("backend");
  const restart = await just("dev-restart-backend");
  assert.equal(restart.status, 1);
  assert.match(restart.stderr, /no dev Vault fixtures yet; 'just dev-start'/);
  assert.equal(alive(backend.pid), true);
  assert.equal(await answers(ports.backend), true);
  assert.equal(fs.existsSync(path.join(folder, "backend.pid")), true);
});

// What `_start-backend` runs in place of `cargo run`. It answers with the
// places it was given, and on TERM notes whether the fixtures were still
// there, which is what a real backend would have seen last.
const STARTED_BACKEND = `
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const { PORT, VAULT_PATH, HATCHDOOR_CACHE_DB, HATCHDOOR_SETTINGS_FILE } = process.env;
const note = path.join(VAULT_PATH, "healthy", "README.md");
process.on("SIGTERM", () => {
  fs.writeFileSync(path.join(__dirname, "stopped"), String(fs.existsSync(note)));
  process.exit(0);
});
http.createServer((_, response) => response.end(JSON.stringify({
  pid: process.pid, index: HATCHDOOR_CACHE_DB, settings: HATCHDOOR_SETTINGS_FILE,
}))).listen(Number(PORT), "127.0.0.1");
`;

async function fixtureScene(t) {
  const { folder, ports, just } = await scene(t);
  fs.writeFileSync(path.join(folder, "backend.cjs"), STARTED_BACKEND);
  t.after(() => just("dev-stop-backend"));
  const backend = async () => {
    for (let attempt = 0; attempt < 100; attempt += 1) {
      if (await answers(ports.backend)) {
        return (await fetch(`http://127.0.0.1:${ports.backend}/`)).json();
      }
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error("the backend did not come back");
  };
  const ok = async (...recipe) => {
    const result = await just(...recipe);
    assert.equal(result.status, 0, result.stderr);
  };
  return { folder, ports, just, ok, backend };
}

test("a reset takes a running backend away from the fixtures and brings it back", async (t) => {
  const { folder, ok, backend } = await fixtureScene(t);
  await ok("dev-vaults", "clean");
  await ok("_start-backend");
  const before = await backend();
  const note = path.join(folder, "vaults", "healthy", "README.md");
  const original = fs.readFileSync(note, "utf8");
  fs.writeFileSync(note, "edited by hand");

  await ok("dev-vaults-reset");
  assert.equal(
    fs.readFileSync(path.join(folder, "stopped"), "utf8"),
    "true",
    "it was gone before the fixtures were",
  );
  const after = await backend();
  assert.notEqual(after.pid, before.pid);
  assert.equal(after.index, before.index);
  assert.equal(fs.readFileSync(note, "utf8"), original);
});

test("each profile has its own index, and they share the settings file", async (t) => {
  const { folder, ok, backend } = await fixtureScene(t);
  await ok("dev-vaults", "clean");
  await ok("_start-backend");
  const clean = await backend();
  assert.equal(clean.index, path.join(folder, "cache", "clean", "hatchdoor-cache.sqlite3"));

  await ok("dev-vaults", "broken");
  const broken = await backend();
  assert.equal(broken.index, path.join(folder, "cache", "broken", "hatchdoor-cache.sqlite3"));
  assert.equal(broken.settings, clean.settings);

  await ok("dev-vaults", "clean");
  assert.equal((await backend()).index, clean.index);
});

test("a backend that was stopped stays stopped through a reset", async (t) => {
  const { folder, ports, ok } = await fixtureScene(t);
  await ok("dev-vaults", "clean");
  await ok("dev-vaults-reset");
  assert.equal(await answers(ports.backend), false);
  assert.equal(fs.existsSync(path.join(folder, "backend.pid")), false);
});

test("a reset refuses while an untracked backend of this checkout serves the fixtures", async (t) => {
  const { folder, start, just } = await scene(t);
  assert.equal((await just("dev-vaults", "clean")).status, 0);
  const note = path.join(folder, "vaults", "healthy", "README.md");
  fs.writeFileSync(note, "still there");
  const byHand = await start("backend", { cwd: ROOT });
  fs.rmSync(path.join(folder, "backend.pid"));
  const reset = await just("dev-vaults-reset");
  assert.equal(reset.status, 1);
  assert.match(reset.stderr, /stop it first/);
  assert.equal(alive(byHand.pid), true);
  assert.equal(fs.readFileSync(note, "utf8"), "still there");
});

test("a reset leaves another worktree's backend alone", async (t) => {
  const { folder, ports, start, just } = await scene(t);
  const other = await start("backend", { cwd: folder });
  fs.rmSync(path.join(folder, "backend.pid"));
  assert.equal((await just("dev-vaults", "clean")).status, 0);
  assert.equal(alive(other.pid), true);
  assert.equal(await answers(ports.backend), true);
  assert.equal(fs.existsSync(path.join(folder, "backend.pid")), false);
});

test("a refused profile fails, and the backend still comes back", async (t) => {
  const { folder, ok, just, backend } = await fixtureScene(t);
  await ok("dev-vaults", "clean");
  await ok("_start-backend");
  await backend();
  const refused = await just("dev-vaults", "mesy");
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /unknown profile 'mesy'/);
  assert.match((await backend()).index, /cache\/clean\//);
  assert.ok(fs.existsSync(path.join(folder, "vaults", "healthy", "README.md")));
});
