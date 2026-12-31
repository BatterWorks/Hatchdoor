import assert from "node:assert/strict";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { TEST_PERSON, codeAt, devAgentKey, devSignIn, own, personFile, reset } from "./dev-person.mjs";
import {
  FAKE_KEY,
  FAKE_TOKEN,
  fakePeople,
  freePort,
  runNode,
  runTo,
  serve,
  writeSetupLink,
} from "./dev-test-support.mjs";
import { ToolError } from "./proto-common.mjs";

// A dev folder and a fake backend, gone again after `check`.
async function withBackend(people, check) {
  const devDir = fs.mkdtempSync(path.join(tmpdir(), "dev-person-test-"));
  const backend = await serve(async (request, response) => {
    if (!(await people.answer(request, response))) {
      response.writeHead(404).end();
    }
  });
  try {
    await check({ devDir, backendPort: backend.port });
  } finally {
    await backend.close();
    fs.rmSync(devDir, { recursive: true, force: true });
  }
}

const kept = (devDir) => JSON.parse(fs.readFileSync(personFile(devDir), "utf8"));

test("the codes are those of RFC 6238", () => {
  const key = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
  assert.equal(codeAt(key, 59_000), "287082");
  assert.equal(codeAt(key, 1_111_111_109_000), "081804");
});

test("the test person sets up an instance nobody has, and signs in after that", async () => {
  const people = fakePeople();
  await withBackend(people, async (at) => {
    writeSetupLink(at.devDir);
    assert.equal((await devSignIn(at)).value, FAKE_TOKEN);
    const person = kept(at.devDir);
    assert.equal(person.sign_in_name, TEST_PERSON);
    assert.equal(person.password, people.password);
    assert.equal(person.authenticator_key, people.key);
    assert.equal(fs.statSync(personFile(at.devDir)).mode & 0o777, 0o600);

    // The sign-in they have serves the next helper.
    people.asked.length = 0;
    assert.equal((await devSignIn(at)).value, FAKE_TOKEN);
    assert.deepEqual(people.asked, ["/api/v1/session"]);
    assert.deepEqual(kept(at.devDir), person);

    // Once it has ended they sign in again, with a code not used yet.
    const { sign_in: _, ...signedOut } = person;
    fs.writeFileSync(personFile(at.devDir), JSON.stringify(signedOut));
    assert.equal((await devSignIn(at)).value, FAKE_TOKEN);
    assert.ok(people.asked.includes("/api/v1/sign-in"));
    assert.deepEqual(kept(at.devDir), person);
    // As the same device, or the app would open on a dialog about a new one.
    assert.equal(people.newDevices, 1);
  });
});

test("the test person makes one agent key, and another once that one is gone", async () => {
  const people = fakePeople();
  await withBackend(people, async (at) => {
    writeSetupLink(at.devDir);
    assert.equal(await devAgentKey(at), FAKE_KEY);
    assert.equal(await devAgentKey(at), FAKE_KEY);
    assert.equal(people.keys.length, 1);
    const [{ level, vaults, ends_at }] = people.keys;
    assert.deepEqual([level, vaults, ends_at], ["read_write", "every", null]);

    // It stays through a new sign-in.
    const { sign_in: _, ...signedOut } = kept(at.devDir);
    fs.writeFileSync(personFile(at.devDir), JSON.stringify(signedOut));
    people.forgetCodes();
    assert.equal(await devAgentKey(at), FAKE_KEY);
    assert.equal(people.keys.length, 1);

    people.keys[0].ended = true;
    people.forgetCodes();
    assert.equal(await devAgentKey(at), FAKE_KEY);
    assert.equal(kept(at.devDir).agent_key.id, "key-2");

    people.connect = false;
    await assert.rejects(devAgentKey(at), /agents can't connect.*HATCHDOOR_MCP_ENABLED=true/);
    assert.equal(people.keys.length, 2);
  });
});

test("a test person from before codes adds one", async () => {
  const people = fakePeople({ state: "signed_out", password: "older" });
  await withBackend(people, async (at) => {
    fs.writeFileSync(
      personFile(at.devDir),
      JSON.stringify({ sign_in_name: TEST_PERSON, password: "older" }),
    );
    assert.equal((await devSignIn(at)).value, FAKE_TOKEN);
    assert.equal(kept(at.devDir).authenticator_key, people.key);
  });
});

test("two helpers at once end up as the same person", async () => {
  await withBackend(fakePeople(), async (at) => {
    writeSetupLink(at.devDir);
    const [one, other] = await Promise.all([devSignIn(at), devSignIn(at)]);
    assert.deepEqual([one.value, other.value], [FAKE_TOKEN, FAKE_TOKEN]);
  });
});

test("a demo has nobody to sign in as", async () => {
  await withBackend({ answer: async () => false }, async (at) => {
    assert.equal(await devSignIn(at), undefined);
  });
  // The kind that shows the app as somebody says so.
  await withBackend(fakePeople({ state: "visiting" }), async (at) => {
    assert.equal(await devSignIn(at), undefined);
  });
});

test("an instance somebody else set up, a damaged one and one that is down are named", async () => {
  const says = (pattern) => (error) =>
    error instanceof ToolError && pattern.test(error.message);
  await withBackend(fakePeople({ state: "signed_out", password: "theirs" }), (at) =>
    assert.rejects(devSignIn(at), says(/somebody else set it up.*just dev-people-reset/)),
  );
  await withBackend(fakePeople({ state: "damaged" }), (at) =>
    assert.rejects(devSignIn(at), says(/lets nobody sign in \(damaged\)/)),
  );
  await assert.rejects(
    devSignIn({ backendPort: await freePort(), devDir: tmpdir() }),
    says(/did not answer.*just dev-start/),
  );
});

test("a reset takes everybody off and keeps the rest of the state", async () => {
  const devDir = fs.mkdtempSync(path.join(tmpdir(), "dev-person-test-"));
  const state = path.join(devDir, "state");
  try {
    writeSetupLink(devDir);
    for (const file of ["people.json", "sign-ins.json", "vault-access.json", "agent-keys.json", "reset-links.json", "sign-in-service.json", "activity.jsonl", "vaults.json"]) {
      fs.writeFileSync(path.join(state, file), "{}");
    }
    fs.writeFileSync(personFile(devDir), "{}");
    fs.writeFileSync(
      path.join(state, "instance.json"),
      JSON.stringify({ people: {}, sign_in_service: {}, versions: { current: "1" } }),
    );
    reset(devDir);
    assert.deepEqual(fs.readdirSync(devDir), ["state"]);
    assert.deepEqual(fs.readdirSync(state).sort(), [
      "activity.jsonl",
      "instance.json",
      "vaults.json",
    ]);
    assert.deepEqual(
      JSON.parse(fs.readFileSync(path.join(state, "instance.json"), "utf8")),
      { versions: { current: "1" } },
    );
    reset(devDir);
  } finally {
    fs.rmSync(devDir, { recursive: true, force: true });
  }
});

test("the test person owns the fixture Vaults nobody has on file yet", () => {
  const devDir = fs.mkdtempSync(path.join(tmpdir(), "dev-person-test-"));
  const state = path.join(devDir, "state");
  const write = (file, content) =>
    fs.writeFileSync(path.join(state, file), JSON.stringify(content));
  const access = () =>
    JSON.parse(fs.readFileSync(path.join(state, "vault-access.json"), "utf8")).vaults;
  try {
    fs.mkdirSync(state);
    write("vaults.json", { vaults: { a: {}, b: {} } });
    own(devDir);
    assert.deepEqual(
      fs.readdirSync(state).sort(),
      ["instance.json", "people.json", "sign-ins.json", "vaults.json"],
      "the setup gives them out, and it is no install of 2.x",
    );

    const people = [
      { id: "p0", sign_in_name: TEST_PERSON, removed_at: "2027-01-15T08:00:00Z" },
      { id: "p1", sign_in_name: "ann", admin: true },
      { id: "p2", sign_in_name: TEST_PERSON, admin: true },
    ];
    write("people.json", { people });
    write("vault-access.json", { schema_version: 1, vaults: [{ vault_id: "a", grants: [] }] });
    own(devDir);
    own(devDir);
    assert.deepEqual(access(), [
      { vault_id: "a", grants: [] },
      { vault_id: "b", owner: "p2", grants: [] },
    ]);

    fs.writeFileSync(path.join(state, "vault-access.json"), "half a fi");
    own(devDir);
    assert.equal(fs.readFileSync(path.join(state, "vault-access.json"), "utf8"), "half a fi");

    // Set up by hand, under another name.
    fs.rmSync(path.join(state, "vault-access.json"));
    write("people.json", { people: people.slice(0, 2) });
    own(devDir);
    assert.deepEqual(access().map((vault) => vault.owner), ["p1", "p1"]);
  } finally {
    fs.rmSync(devDir, { recursive: true, force: true });
  }
});

test("dev-wait signs the test person up and prints no secret", async () => {
  const people = fakePeople();
  await withBackend(people, async ({ devDir }) => {
    writeSetupLink(devDir);
    const server = await serve(async (request, response) => {
      if (!(await people.answer(request, response))) {
        response.writeHead(200).end();
      }
    });
    const wait = (...rest) =>
      runNode([
        path.join(import.meta.dirname, "dev-wait.mjs"),
        ...["--backend-port", String(server.port), "--frontend-port", String(server.port)],
        ...["--dev-dir", devDir, ...rest, "10"],
      ]);
    try {
      const nobody = await wait("--only", "backend", "--nobody");
      assert.equal(nobody.status, 0, nobody.stderr);
      assert.equal(people.state, "not_set_up");

      const run = await wait();
      assert.equal(run.status, 0, run.stderr);
      assert.match(run.stdout, /dev-tester can sign in; the password and the authenticator key are in .*test-person\.json/);
      const said = run.stdout + run.stderr;
      for (const secret of [FAKE_TOKEN, people.password, people.key]) {
        assert.ok(!said.includes(secret));
      }

      // The server is up whoever set it up, so this is said and no failure.
      fs.rmSync(personFile(devDir));
      const stranger = await wait();
      assert.equal(stranger.status, 0, stranger.stderr);
      assert.match(stranger.stdout, /nobody was signed in: .*somebody else set it up/);
    } finally {
      await server.close();
    }
  });
});

test("dev-browser-sign-in gives the dev frontend's pages the cookie, and nobody else", async () => {
  await withBackend(fakePeople(), async ({ devDir, backendPort }) => {
    writeSetupLink(devDir);
    const port = await freePort();
    const origin = "http://127.0.0.1:5173";
    const helper = runTo(
      "timeout",
      [
        "8",
        process.execPath,
        path.join(import.meta.dirname, "dev-browser-sign-in.mjs"),
        ...["--port", String(port), "--backend-port", String(backendPort)],
        ...["--dev-dir", devDir, "--origin", origin],
      ],
    );
    const ask = (headers) => fetch(`http://127.0.0.1:${port}/`, { headers });
    let answer;
    for (let left = 60; !answer && left > 0; left -= 1) {
      answer = await ask({ origin }).catch(
        () => new Promise((resolve) => setTimeout(resolve, 100)),
      );
    }
    assert.equal(answer.status, 204);
    assert.equal(
      answer.headers.get("set-cookie"),
      `hatchdoor_sign_in_f4ke=${FAKE_TOKEN}; Path=/; HttpOnly; SameSite=Lax`,
    );
    assert.equal(answer.headers.get("access-control-allow-origin"), origin);
    for (const headers of [{}, { origin: "http://evil.example" }]) {
      const refused = await ask(headers);
      assert.equal(refused.status, 403);
      assert.equal(refused.headers.get("set-cookie"), null);
    }
    const { stdout, stderr } = await helper;
    assert.match(stdout, /signing browsers in from/);
    assert.ok(!(stdout + stderr).includes(FAKE_TOKEN));
  });
});
