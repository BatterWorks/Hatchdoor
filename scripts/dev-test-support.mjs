// What the tests of the live-acceptance helpers share (#616): running a
// helper as its own process while a fake server answers it from this one.

import { execFile } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

// A secret no real server has, so finding it in output is always a leak.
export const FAKE_TOKEN = "fake-token-3f9c1e7a5b2d";

// The people half of a fake backend: answers the routes `dev-person.mjs` uses
// and says whether it did. `state` is what the session route tells; setting it
// up or signing in with `password` gives the sign-in `FAKE_TOKEN`.
export function fakePeople({ state = "not_set_up", code = "the-code", password } = {}) {
  const people = {
    state,
    password,
    asked: [],
    isSignedIn: (request) =>
      request.headers.cookie === `hatchdoor_sign_in_f4ke=${FAKE_TOKEN}`,
    async answer(request, response) {
      const { pathname } = new URL(request.url, "http://fake");
      if (!["/api/v1/session", "/api/v1/setup", "/api/v1/sign-in"].includes(pathname)) {
        return false;
      }
      people.asked.push(pathname);
      if (pathname === "/api/v1/session") {
        response.writeHead(200).end(JSON.stringify({ state: people.state }));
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
      people.state = "signed_out";
      people.password = body.password;
      response
        .writeHead(200, {
          "set-cookie": `hatchdoor_sign_in_f4ke=${FAKE_TOKEN}; Path=/; HttpOnly`,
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
