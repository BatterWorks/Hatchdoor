// `.claude/cloud-prepare.sh` compiles the libraries before a cloud session
// starts (#953). Cargo reuses them only for the same flags, so a change to the
// test line of `just check` that misses the script wastes the whole compile,
// and nothing else would show it.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (file) =>
  readFileSync(new URL(`../${file}`, import.meta.url), "utf8");

test("the cloud preparation compiles with the flags `just check` tests with", () => {
  const recipe = read("justfile").match(/^check:.*\n(?:[ \t]+.*\n|\n)+/m)?.[0];
  const checked = recipe?.match(/cargo test (.+)$/m)?.[1].trim();
  assert.ok(checked, "no `cargo test` line in the justfile's `check` recipe");

  const prepared = read(".claude/cloud-prepare.sh").match(
    /cargo test --locked (.+) --no-run/,
  )?.[1];
  assert.equal(prepared, checked);
});
