// What the tests of the live-acceptance helpers share (#616): running a
// helper as its own process while a fake server answers it from this one.

import { execFile } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

import { codeAt } from "./dev-person.mjs";

// A secret no real server has, so finding it in output is always a leak.
export const FAKE_TOKEN = "fake-token-3f9c1e7a5b2d";
export const FAKE_KEY = "fake-key-9d1b7c4e2a60";

// The people half of a fake backend: answers the routes `dev-person.mjs` uses
// and says whether it did. `state` is what the session route tells; setting it
// up or signing in with `password` and an unused code of `key` gives the
// sign-in `FAKE_TOKEN`, and a proof with one gives the agent key `FAKE_KEY`
// (`keys` counts them, `connect` is the switch over them). Without a `key` on file, a sign-in adds the one it
// brings. `newDevices` counts the sign-ins from a browser it did not know.
export function fakePeople({ state = "not_set_up", code = "the-code", password, key } = {}) {
  const used = new Set();
  // Whether `typed` is a code of `key` that nobody used yet, which uses it.
  const isTaken = (key, typed) => {
    const shown = [0, 30_000].map((ahead) => codeAt(key, Date.now() + ahead));
    const isGood = shown.includes(typed) && !used.has(typed);
    used.add(typed);
    return isGood;
  };
  const people = {
    state,
    password,
    key,
    asked: [],
    newDevices: 0,
    keys: [],
    connect: true,
    isSignedIn: (request) =>
      request.headers.cookie === `hatchdoor_sign_in_f4ke=${FAKE_TOKEN}`,
    // As if the codes used so far were long gone.
    forgetCodes: () => used.clear(),
    // The person's own page, and making a key on it.
    async answerOwn(pathname, request, response) {
      people.asked.push(pathname);
      if (!people.isSignedIn(request)) {
        response.writeHead(401).end("{}");
      } else if (request.method === "GET") {
        const agents = { connect: people.connect, change_notes: true };
        response.writeHead(200).end(JSON.stringify({ agent_keys: people.keys, agents }));
      } else {
        const { proof, ...key } = JSON.parse(await bodyOf(request));
        if (isTaken(people.key, proof)) {
          const id = `key-${people.keys.length + 1}`;
          people.keys.push({ ...key, id, ended: false });
          response.writeHead(201).end(JSON.stringify({ id, key: FAKE_KEY, address: null }));
        } else {
          response.writeHead(403).end(JSON.stringify({ code: "wrong_proof" }));
        }
      }
      return true;
    },
    async answer(request, response) {
      const { pathname } = new URL(request.url, "http://fake");
      if (pathname.startsWith("/api/v1/me")) {
        return people.answerOwn(pathname, request, response);
      }
      if (!["/api/v1/session", "/api/v1/setup", "/api/v1/sign-in"].includes(pathname)) {
        return false;
      }
      people.asked.push(pathname);
      if (pathname === "/api/v1/session") {
        response.writeHead(200).end(
          JSON.stringify(
            people.isSignedIn(request) && people.state === "signed_out"
              ? { state: "signed_in", person: { sign_in_name: "dev-tester" } }
              : { state: people.state },
          ),
        );
        return true;
      }
      const body = JSON.parse(await bodyOf(request));
      const taken =
        pathname === "/api/v1/setup"
          ? people.state === "not_set_up" && body.code === code
          : people.state === "signed_out" && body.password === people.password;
      if (!taken) {
        response.writeHead(401).end("{}");
        return true;
      }
      const known = people.key ?? body.authenticator_key;
      const typed = body.authenticator_code;
      if (!isTaken(known, typed)) {
        response.writeHead(401).end(JSON.stringify({ code: "wrong_authenticator_code" }));
        return true;
      }
      people.key = known;
      people.state = "signed_out";
      people.password = body.password;
      const device = "hatchdoor_device_f4ke=the-device";
      people.newDevices += request.headers.cookie?.includes(device) ? 0 : 1;
      response
        .writeHead(200, {
          "set-cookie": [
            `hatchdoor_sign_in_f4ke=${FAKE_TOKEN}; Path=/; HttpOnly`,
            `${device}; Path=/; HttpOnly`,
          ],
        })
        .end("{}");
      return true;
    },
  };
  return people;
}

// The dev folder's setup link, as the server writes it.
export function writeSetupLink(devDir, code = "the-code") {
  fs.mkdirSync(path.join(devDir, "state"), { recursive: true });
  fs.writeFileSync(
    path.join(devDir, "state", "setup-link.txt"),
    `# Open this link in a browser to set up Hatchdoor.\nhttp://127.0.0.1:1/setup#${code}\n`,
  );
}

// Run a command to its end without blocking this process, which a fake
// server may be answering from. Never rejects: the status tells.
export function runTo(command, args, { env = {}, input, cwd } = {}) {
  return new Promise((resolve) => {
    const child = execFile(
      command,
      args,
      { env: { ...process.env, ...env }, cwd, encoding: "utf8" },
      (error, stdout, stderr) => {
        resolve({ status: error ? (error.code ?? 1) : 0, stdout, stderr });
      },
    );
    child.stdin.end(input ?? "");
  });
}

export function runNode(args, options) {
  return runTo(process.execPath, args, options);
}

// Serve `handler` on a free port of 127.0.0.1. Resolves with the port and a
// `close` that also drops connections kept open.
export function serve(handler) {
  return new Promise((resolve) => {
    const server = http.createServer(handler);
    server.listen(0, "127.0.0.1", () => {
      resolve({
        port: server.address().port,
        close: () =>
          new Promise((done) => {
            server.close(done);
            server.closeAllConnections();
          }),
      });
    });
  });
}

// A port nothing listens on: one that was free a moment ago.
export async function freePort() {
  const server = await serve(() => {});
  await server.close();
  return server.port;
}

export function bodyOf(request) {
  return new Promise((resolve) => {
    let text = "";
    request.on("data", (chunk) => (text += chunk));
    request.on("end", () => resolve(text));
  });
}
