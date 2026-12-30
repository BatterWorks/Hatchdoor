// The test person of the dev server (#1034): who the live-acceptance helpers
// sign in as. Hatchdoor opens for nobody without a sign-in, so on a dev
// instance nobody has set up yet, the first helper that needs one finishes the
// setup as `dev-tester`, with a password it makes up.
//
// The name and the password are kept in `.dev/test-person.json`, readable by
// its owner only and ignored by Git, so a person can sign in to the dev app
// with them too. No helper prints the password or a sign-in.
//
//     node scripts/dev-person.mjs reset <dev folder>
//
// takes everybody off a stopped dev instance, which then starts as one nobody
// has set up. `just dev-people-reset` stops and starts it around that.

import { randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { BACKEND_PORT, DEV_DIR, DEV_HOST, notAnswering, sleep } from "./dev-common.mjs";
import { ToolError, run } from "./proto-common.mjs";

export const TEST_PERSON = "dev-tester";
// `src/people/setup_link.rs`.
const LINK_FILES = ["setup-link.txt", "setup-link-fresh.txt"];
// `src/people/files.rs`, and the part of `instance.json` that says they were
// written (`src/people/mod.rs`).
const PEOPLE_FILES = ["people.json", "sign-ins.json"];
const WRITTEN_SECTION = "people";
// `SIGN_IN_COOKIE` in `src/auth.rs`, and the instance's own mark after it.
const COOKIE = /^(hatchdoor_sign_in_[^=]+)=([^;]+)/;

const RESET = "`just dev-people-reset` takes everybody off the dev instance";

export function personFile(devDir = DEV_DIR) {
  return path.join(devDir, "test-person.json");
}

function keptPerson(devDir) {
  try {
    return JSON.parse(fs.readFileSync(personFile(devDir), "utf8"));
  } catch {
    return undefined;
  }
}

// Written whole and then moved into place, so a helper running beside this
// one never reads half of it.
function savePerson(devDir, person) {
  const file = personFile(devDir);
  const fresh = `${file}.${process.pid}`;
  fs.writeFileSync(fresh, `${JSON.stringify(person, null, 2)}\n`, { mode: 0o600 });
  fs.renameSync(fresh, file);
}

// The codes of the setup links on file. The server says which one works.
function setupCodes(devDir) {
  return LINK_FILES.flatMap((file) => {
    try {
      const text = fs.readFileSync(path.join(devDir, "state", file), "utf8");
      return /^[^#\n]*\/setup#(\S+)$/m.exec(text)?.[1] ?? [];
    } catch {
      return [];
    }
  });
}

// The sign-in cookie of the test person, `{ name, value }`, setting the instance up
// first when nobody has. `undefined` on a demo, which has no sign-in.
export async function devSignIn({ backendPort = BACKEND_PORT, devDir = DEV_DIR } = {}) {
  const origin = `http://${DEV_HOST}:${backendPort}`;
  const ask = async (route, body) => {
    try {
      return await fetch(origin + route, {
        method: body ? "POST" : "GET",
        headers: {
          "user-agent": "hatchdoor-dev-helper",
          ...(body ? { "content-type": "application/json" } : {}),
        },
        body: body && JSON.stringify(body),
      });
    } catch {
      throw new ToolError(notAnswering("dev server", origin));
    }
  };

  // More than once, for a helper beside this one that is finishing the setup
  // at the same moment.
  for (let attempt = 0; attempt < 10; attempt += 1) {
    const session = await ask("/api/v1/session");
    if (session.status === 404) {
      return undefined;
    }
    const { state } = await session.json().catch(() => ({}));
    if (state === "not_set_up") {
      const person = {
        sign_in_name: TEST_PERSON,
        password: randomBytes(24).toString("base64url"),
      };
      for (const code of setupCodes(devDir)) {
        const answer = await ask("/api/v1/setup", {
          code,
          ...person,
          keep_signed_in: false,
        });
        if (answer.ok) {
          savePerson(devDir, person);
          return cookieOf(answer);
        }
      }
    } else if (state === "signed_out") {
      const person = keptPerson(devDir);
      if (person) {
        const answer = await ask("/api/v1/sign-in", {
          sign_in_name: person.sign_in_name,
          password: person.password,
          keep_signed_in: false,
        });
        if (answer.ok) {
          return cookieOf(answer);
        }
      }
    } else {
      throw new ToolError(
        `the dev server lets nobody sign in (${state ?? `status ${session.status}`}); its log says why, and ${RESET}`,
      );
    }
    await sleep(200);
  }
  throw new ToolError(
    `the test person could not sign in to the dev server: somebody else set it up, or its setup link is gone. ${RESET}`,
  );
}

function cookieOf(answer) {
  const [, name, value] = COOKIE.exec(answer.headers.get("set-cookie") ?? "") ?? [];
  if (!value) {
    throw new ToolError("the dev server signed the test person in without a cookie");
  }
  return { name, value };
}

// The headers that send `signIn` with a request, none on a demo.
export function signInHeaders(signIn) {
  return signIn ? { cookie: `${signIn.name}=${signIn.value}` } : {};
}

// The same for a Playwright browser context at `origin`.
export function browserCookies(signIn, origin) {
  return signIn
    ? [{ ...signIn, url: origin, httpOnly: true, sameSite: "Lax" }]
    : [];
}

// Take everybody off a stopped dev instance. The activity record stays.
export function reset(devDir) {
  const state = path.join(devDir, "state");
  for (const file of [...PEOPLE_FILES, ...LINK_FILES]) {
    fs.rmSync(path.join(state, file), { force: true });
  }
  fs.rmSync(personFile(devDir), { force: true });
  const instance = path.join(state, "instance.json");
  let kept;
  try {
    kept = JSON.parse(fs.readFileSync(instance, "utf8"));
  } catch {
    return;
  }
  delete kept[WRITTEN_SECTION];
  fs.writeFileSync(instance, `${JSON.stringify(kept, null, 2)}\n`);
}

if (process.argv[1] === import.meta.filename) {
  await run(async () => {
    const [verb, devDir, ...extra] = process.argv.slice(2);
    if (verb !== "reset" || !devDir || extra.length) {
      throw new ToolError("usage: just dev-people-reset");
    }
    reset(path.resolve(devDir));
  });
}
