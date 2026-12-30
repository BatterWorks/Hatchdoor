// `just dev-browser-sign-in` (#1034): signs a test browser in to the dev app
// as the test person (`dev-person.mjs`).
//
// The sign-in is a cookie, and must not pass through a tool call or a
// transcript to get into the browser. This answers the dev frontend's pages
// with it, on a port of its own: a cookie belongs to the host whatever the
// port, so the page only has to ask, and its scripts never see the value.
//
// It stops by itself after LIFETIME_MS, so a forgotten helper does not keep
// answering.

import http from "node:http";
import { BACKEND_PORT, DEV_DIR, DEV_HOST, portFrom, takeOption } from "./dev-common.mjs";
import { browserCookies, devSignIn } from "./dev-person.mjs";
import { ToolError, run } from "./proto-common.mjs";

const LIFETIME_MS = 15 * 60 * 1000;

async function main() {
  const args = process.argv.slice(2);
  const port = portFrom(takeOption(args, "--port"));
  const backendPort = portFrom(takeOption(args, "--backend-port"), BACKEND_PORT);
  const devDir = takeOption(args, "--dev-dir") ?? DEV_DIR;
  const origins = [];
  for (let origin; (origin = takeOption(args, "--origin")); ) {
    origins.push(origin);
  }
  if (!port || !origins.length || args.length) {
    throw new ToolError("usage: just dev-browser-sign-in");
  }
  const [cookie] = browserCookies(await devSignIn({ backendPort, devDir }), "");
  if (!cookie) {
    throw new ToolError("the dev instance is a demo, which has no sign-in");
  }
  const server = http.createServer((request, response) => {
    // The page's fetch to another port always names its origin. A request
    // that names another one, or none, gets nothing.
    const { origin } = request.headers;
    if (request.method !== "GET" || !origins.includes(origin)) {
      response.writeHead(403).end();
      return;
    }
    response
      .writeHead(204, {
        "set-cookie": `${cookie.name}=${cookie.value}; Path=/; HttpOnly; SameSite=${cookie.sameSite}`,
        "cache-control": "no-store",
        "access-control-allow-origin": origin,
        "access-control-allow-credentials": "true",
        vary: "Origin",
      })
      .end();
  });
  server.listen(port, DEV_HOST, () =>
    console.log(`signing browsers in from http://${DEV_HOST}:${port}/ for 15 minutes`),
  );
  setTimeout(() => {
    console.log("15 minutes are over, stopped");
    server.close();
    server.closeAllConnections();
  }, LIFETIME_MS);
}

if (process.argv[1] === import.meta.filename) {
  await run(main);
}
