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
# included, or the session cannot reuse it. Nothing here may need a secret.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

# Seconds after the start at which the compile is stopped.
deadline=185
status=0

# Runs one build step in what is left of the time.
build() {
  local left=$((deadline - SECONDS))
  [ "$left" -gt 0 ] || return 0
  timeout -k 5 "$left" "$@"
  local code=$?
  echo "${SECONDS}s: $* exit=$code (124 is the time limit)"
  [ "$code" -eq 0 ] || [ "$code" -eq 124 ] || status=1
}

(cd frontend && npm ci --no-audit --no-fund) &
npm=$!
cargo fetch --locked || status=1
wait "$npm" || status=1
echo "${SECONDS}s: downloads done"

# OpenSSL's C code is one step of about a minute that other libraries wait for.
# Cargo starts it late when left alone, and a step cut short is lost.
build cargo build --locked -p openssl-sys
build cargo test --locked --all --features eval --no-run

exit "$status"
