#!/usr/bin/env bash
# Prepares a Claude Code cloud machine for this repository: downloads the
# libraries it uses and compiles as many of the Rust ones as fit.
#
# The setup script of the cloud environment runs this once as root from the
# repository's root, on a fresh clone, and keeps the disk for later sessions.
# It stops this script after 200 seconds. The Rust libraries alone take longer
# than that, so the script stops itself first and the session compiles the rest.
#
# The compile must match the test line of `just check` (justfile), features
# included, or the session cannot reuse it; scripts/cloud-prepare.test.mjs
# holds the two equal. Nothing here may need a secret.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

# Seconds after the start at which whatever still runs is stopped.
deadline=185
status=0

# Runs a command in what is left of the time and says how it ended.
within_deadline() {
  local left=$((deadline - SECONDS)) code=124
  if [ "$left" -gt 0 ]; then
    timeout -k 5 "$left" "$@"
    code=$?
  fi
  echo "${SECONDS}s: $* exit=$code (124 is the time limit)"
  return "$code"
}

# A half-installed node_modules would look installed to a session.
(cd frontend && { within_deadline npm ci --no-audit --no-fund || { rm -rf node_modules; exit 1; }; }) &
npm=$!
within_deadline cargo fetch --locked || status=1
wait "$npm" || status=1

# OpenSSL's C code is one step of about a minute that other libraries wait for.
# Cargo starts it late when left alone, and a step cut short is lost.
within_deadline cargo build --locked -p openssl-sys || status=1
# Reaching the time limit here is expected.
within_deadline cargo test --locked --all --features eval --no-run || [ $? -eq 124 ] || status=1

exit "$status"
