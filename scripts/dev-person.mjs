// The test person of the dev server (#1034): who the live-acceptance helpers
// sign in as. Hatchdoor opens for nobody without a sign-in, so on a dev
// instance nobody has set up yet, the first helper that needs one finishes the
// setup as `dev-tester`, with a password and an authenticator key it makes up.
//
// They are kept in `.dev/test-person.json`, readable by its owner only and
// ignored by Git, so a person can sign in to the dev app with them too: the
// key goes in any authenticator app. The last sign-in is kept there as well
// and used while it stands, because the server takes each code once and shows
// a new one every 30 seconds only. Their agent key, which `just mcp-call` and
// `just conformance` send, is kept there too (#1042). No helper prints any of
// them.
//
//     node scripts/dev-person.mjs reset <dev folder>
//
// takes everybody off a stopped dev instance, which then starts as one nobody
// has set up. `just dev-people-reset` stops and starts it around that.
//
//     node scripts/dev-person.mjs own <dev folder>
//
// makes the test person the owner of the fixture Vaults of a stopped dev
// instance (#1039). The setup does that for the Vaults it finds, and a profile
// chosen later lists others. Every start of the backend runs it.

import { createHmac, randomBytes } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { BACKEND_PORT, DEV_DIR, DEV_HOST, notAnswering, sleep } from "./dev-common.mjs";
import { ToolError, run } from "./proto-common.mjs";

export const TEST_PERSON = "dev-tester";
const TEST_KEY = "The dev helpers";
// `src/people/setup_link.rs`.
const LINK_FILES = ["setup-link.txt", "setup-link-fresh.txt"];
// `src/people/files.rs`, and the part of `instance.json` that says they were
// written (`src/people/mod.rs`).
const VAULT_ACCESS_FILE = "vault-access.json";
const PEOPLE_FILES = ["people.json", "sign-ins.json", "agent-keys.json", VAULT_ACCESS_FILE];
// `src/people/getting_back_in.rs`.
const RESET_LINKS_FILE = "reset-links.json";
const WRITTEN_SECTION = "people";
// `src/people/sign_in_service.rs`: the file, and what the last start saw.
const SERVICE_FILE = "sign-in-service.json";
const SERVICE_SECTION = "sign_in_service";
// `SIGN_IN_COOKIE` in `src/auth.rs`, and the instance's own mark after it.
const COOKIE = /^(hatchdoor_sign_in_[^=]+)=([^;]+)/;
// `DEVICE_COOKIE` there, set beside it. Sent back at the next sign-in, or
// each one would count as a new device and the app would open on a dialog
// about it.
const DEVICE = /(hatchdoor_device_[^=]+)=([^;]+)/;

const BASE32 = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const STEP_MS = 30_000;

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

function newKey() {
  // 32 letters hold the 20 bytes a key has.
  return [...randomBytes(32)].map((byte) => BASE32[byte & 31]).join("");
}

// The six digits an authenticator app holding `key` shows at `moment`
// (RFC 6238).
export function codeAt(key, moment) {
  const bits = [...key]
    .map((letter) => BASE32.indexOf(letter).toString(2).padStart(5, "0"))
    .join("");
  const bytes = bits.match(/.{8}/g).map((byte) => Number.parseInt(byte, 2));
  const step = Buffer.alloc(8);
  step.writeBigUInt64BE(BigInt(Math.floor(moment / STEP_MS)));
  const tag = createHmac("sha1", Buffer.from(bytes)).update(step).digest();
  const number = tag.readUInt32BE(tag.at(-1) & 15) & 0x7fffffff;
  return String(number % 1_000_000).padStart(6, "0");
}

// `ask(route, body, headers)` of the dev server on `backendPort`.
function serverAt(backendPort) {
  const origin = `http://${DEV_HOST}:${backendPort}`;
  return async (route, body, headers = {}) => {
    try {
      return await fetch(origin + route, {
        method: body ? "POST" : "GET",
        headers: {
          "user-agent": "hatchdoor-dev-helper",
          ...headers,
          ...(body ? { "content-type": "application/json" } : {}),
        },
        body: body && JSON.stringify(body),
      });
    } catch {
      throw new ToolError(notAnswering("dev server", origin));
    }
  };
}

// The sign-in cookie of the test person, `{ name, value }`, setting the
// instance up first when nobody has. `undefined` on a demo, which has no
// sign-in.
export async function devSignIn({ backendPort = BACKEND_PORT, devDir = DEV_DIR } = {}) {
  const ask = serverAt(backendPort);
  // Send `body` with the code of `key`. When that one was used already, the
  // server also takes the next.
  const enter = async (route, body, key, device) => {
    let answer;
    for (const ahead of [0, STEP_MS]) {
      const sent = {
        ...body,
        keep_signed_in: false,
        authenticator_key: key,
        authenticator_code: codeAt(key, Date.now() + ahead),
      };
      answer = await ask(route, sent, signInHeaders(device));
      if (answer.ok || (await refusalOf(answer)) !== "wrong_authenticator_code") {
        break;
      }
    }
    return answer;
  };
  const keep = (person, answer) => {
    const sign_in = cookieOf(answer);
    const [, name, value] = DEVICE.exec(answer.headers.get("set-cookie") ?? "") ?? [];
    savePerson(devDir, { ...person, sign_in, ...(value && { device: { name, value } }) });
    return sign_in;
  };

  // More than once, for a helper beside this one that is finishing the setup
  // or signing in at the same moment.
  let left = 10;
  while (left > 0) {
    const kept = keptPerson(devDir);
    const session = await ask("/api/v1/session", undefined, signInHeaders(kept?.sign_in));
    if (session.status === 404) {
      return undefined;
    }
    const { state, person: signedIn } = await session.json().catch(() => ({}));
    // A demo that shows the app as somebody (ADR-63).
    if (state === "visiting") {
      return undefined;
    }
    if (state === "signed_in" && signedIn?.sign_in_name === kept?.sign_in_name) {
      return kept.sign_in;
    } else if (state === "not_set_up") {
      const person = {
        sign_in_name: TEST_PERSON,
        password: randomBytes(24).toString("base64url"),
      };
      const authenticator_key = newKey();
      for (const code of setupCodes(devDir)) {
        const answer = await enter("/api/v1/setup", { code, ...person }, authenticator_key);
        if (answer.ok) {
          return keep({ ...person, authenticator_key }, answer);
        }
      }
    } else if (state === "signed_out") {
      if (kept?.password) {
        // One kept from before codes has no key, and adds one here.
        const { sign_in_name, password, authenticator_key = newKey(), agent_key } = kept;
        const person = { sign_in_name, password };
        const answer = await enter("/api/v1/sign-in", person, authenticator_key, kept.device);
        if (answer.ok) {
          return keep({ ...person, authenticator_key, ...(agent_key && { agent_key }) }, answer);
        }
        if (kept.authenticator_key && (await refusalOf(answer)) === "wrong_authenticator_code") {
          // Both codes were used a moment ago. The next one comes within 30
          // seconds, and a helper beside this one may sign in before that.
          left -= 0.25;
          await sleep(1000);
          continue;
        }
      }
    } else {
      throw new ToolError(
        `the dev server lets nobody sign in (${state ?? `status ${session.status}`}); its log says why, and ${RESET}`,
      );
    }
    left -= 1;
    await sleep(200);
  }
  throw new ToolError(
    `the test person could not sign in to the dev server: somebody else set it up, or its setup link is gone. ${RESET}`,
  );
}

// An agent key of the test person that may read and write wherever they can,
// made when they have none that still works. `undefined` on a demo.
export async function devAgentKey({ backendPort = BACKEND_PORT, devDir = DEV_DIR } = {}) {
  const signIn = await devSignIn({ backendPort, devDir });
  if (!signIn) {
    return undefined;
  }
  const ask = serverAt(backendPort);
  const headers = signInHeaders(signIn);
  const kept = keptPerson(devDir);
  const page = await (await ask("/api/v1/me", undefined, headers)).json();
  if (!page.agents.connect) {
    throw new ToolError(
      "agents can't connect to the dev server: set HATCHDOOR_MCP_ENABLED=true in .env and restart it, or switch that on in Settings, under Agent access",
    );
  }
  const works = page.agent_keys.some(
    (key) =>
      key.id === kept.agent_key?.id &&
      !key.ended &&
      key.level === "read_write" &&
      key.vaults === "every",
  );
  if (works) {
    return kept.agent_key.secret;
  }
  // A code counts once, and the last sign-in may have used the one of now and
  // the next, so this can take until the one after those.
  for (let left = 70; left > 0; left -= 1) {
    for (const ahead of [0, STEP_MS]) {
      const answer = await ask(
        "/api/v1/me/agent-keys",
        {
          name: TEST_KEY,
          level: "read_write",
          vaults: "every",
          ends_at: null,
          proof: codeAt(kept.authenticator_key, Date.now() + ahead),
        },
        headers,
      );
      if (answer.ok) {
        const { id, key: secret } = await answer.json();
        savePerson(devDir, { ...keptPerson(devDir), agent_key: { id, secret } });
        return secret;
      }
      const refusal = await refusalOf(answer);
      if (refusal !== "wrong_proof") {
        throw new ToolError(
          `the dev server made no agent key for the test person (${refusal ?? answer.status})`,
        );
      }
    }
    await sleep(1000);
  }
  throw new ToolError("the dev server took none of the test person's codes");
}

// The code of a refusal. Can be asked twice of one answer.
async function refusalOf(answer) {
  const body = await answer.clone().json().catch(() => ({}));
  return body.code;
}

function cookieOf(answer) {
  const [, name, value] = COOKIE.exec(answer.headers.get("set-cookie") ?? "") ?? [];
  if (!value) {
    throw new ToolError("the dev server signed the test person in without a cookie");
  }
  return { name, value };
}

// The headers that send `signIn` with a request, none without one.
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
  for (const file of [...PEOPLE_FILES, ...LINK_FILES, RESET_LINKS_FILE, SERVICE_FILE]) {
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
  delete kept[SERVICE_SECTION];
  fs.writeFileSync(instance, `${JSON.stringify(kept, null, 2)}\n`);
}

function beginAsFresh(state) {
  const at = (file) => path.join(state, file);
  const write = (file, content) =>
    fs.writeFileSync(at(file), `${JSON.stringify(content, null, 2)}\n`, { mode: 0o600 });
  let kept = { schema_version: 1 };
  try {
    kept = JSON.parse(fs.readFileSync(at("instance.json"), "utf8"));
  } catch {
    // None yet.
  }
  const [people, signIns] = PEOPLE_FILES;
  if (!fs.existsSync(at("vaults.json")) || fs.existsSync(at(people)) || kept[WRITTEN_SECTION]) {
    return;
  }
  write(people, { schema_version: 1, people: [] });
  write(signIns, { schema_version: 1, sign_ins: [] });
  write("instance.json", { ...kept, [WRITTEN_SECTION]: { files_written_by: "the dev helpers" } });
}

// Give every listed Vault the server has nothing on file about to the test
// person, or to the first admin when somebody set the instance up by hand. One
// that is on file stays as it is, also when its owner was removed.
//
// A state folder with a Vault list and nobody on file is what 2.x leaves, and
// the server would update it as one. The dev instance is none, so this says so
// first, the way a first start does.
export function own(devDir) {
  const state = path.join(devDir, "state");
  beginAsFresh(state);
  const read = (file) => {
    try {
      return JSON.parse(fs.readFileSync(path.join(state, file), "utf8"));
    } catch {
      return undefined;
    }
  };
  const here = (read("people.json")?.people ?? []).filter((person) => !person.removed_at);
  const owner =
    here.find((person) => person.sign_in_name === TEST_PERSON) ??
    here.find((person) => person.admin);
  const file = path.join(state, VAULT_ACCESS_FILE);
  const kept = read(VAULT_ACCESS_FILE);
  // Damage is the server's to report. Nobody on file: the setup gives them out.
  if (!owner || (!kept && fs.existsSync(file))) {
    return;
  }
  const vaults = kept?.vaults ?? [];
  const onFile = new Set(vaults.map((vault) => vault.vault_id));
  const fresh = Object.keys(read("vaults.json")?.vaults ?? {})
    .filter((id) => !onFile.has(id))
    .map((vault_id) => ({ vault_id, owner: owner.id, grants: [] }));
  if (fresh.length) {
    const all = { schema_version: 1, ...kept, vaults: [...vaults, ...fresh] };
    fs.writeFileSync(file, `${JSON.stringify(all, null, 2)}\n`, { mode: 0o600 });
  }
}

const VERBS = { reset, own };

if (process.argv[1] === import.meta.filename) {
  await run(async () => {
    const [verb, devDir, ...extra] = process.argv.slice(2);
    if (!Object.hasOwn(VERBS, verb) || !devDir || extra.length) {
      throw new ToolError("usage: dev-person.mjs reset|own <.dev folder>");
    }
    VERBS[verb](path.resolve(devDir));
  });
}
