# Dev server lifecycle. See AGENTS.md for why this exists instead of raw
# `cargo run` / `npm run dev`.

# Share build artifacts across linked worktrees through the primary checkout.
# Explicit environment values still win for hosts with a dedicated build disk.
git_common_dir := `git rev-parse --path-format=absolute --git-common-dir`
git_common_parent := parent_directory(git_common_dir)
# Beside a bare clone's worktrees there is no primary checkout, and the folder
# that holds the clone may hold other projects.
primary_checkout := if file_name(git_common_dir) == ".git" { git_common_parent } else { justfile_directory() }
cargo_target_dir := env_var_or_default("CARGO_TARGET_DIR", git_common_parent + "/target")
cargo_home := env_var_or_default("CARGO_HOME", env_var("HOME") + "/.cargo")
cargo_tmp_dir := env_var_or_default("HATCHDOOR_TMPDIR", cargo_target_dir + "/tmp")

# Every dev port stays below 32768, where Linux starts handing out source
# ports. Above it, any outgoing connection can be given a server's port and
# keep it for a minute after it closes, with no process left to stop: Vite's
# proxy, asking for a backend that was still starting, connected to itself
# that way (#976). `cargo run` by hand keeps the product's 42824.
backend_port := "24824"
frontend_port := "5173"
browser_sign_in_port := "24825"
dev_dir := ".dev"
dev_root := absolute_path(dev_dir)
# What `_start-backend` runs; the tests of these recipes put a stand-in here.
backend_command := "cargo run"
target_warn_gb := "20"

# Dev-only Vault collection registry. The deployed default (/data/state) does
# not exist outside the container, so local dev keeps its own alongside the
# pid/log files. See scripts/dev-vaults.sh for the fixture profiles.
export HATCHDOOR_VAULT_REGISTRY_PATH := dev_root + "/state/vaults.json"

# The people folder of the dev backend, with the home folder of each person.
# Set on the backend's own command line, like the Vault mount below.
dev_people := dev_root + "/people"

# The dev backend's Vault mount (VAULT_PATH): the fixture folder, whatever
# .env says, so a dev instance mirrors a deployment where every Vault sits
# under the mount (#751). Set on the backend's own command line, not exported,
# so the test recipes keep the default.
dev_vault_mount := dev_root + "/vaults"

# `just` for a recipe that calls another one, with the variables above as they
# are in this run: a plain call would fall back to the defaults.
this_just := quote(just_executable()) + " --set dev_dir " + quote(dev_dir) + " --set backend_port " + backend_port + " --set frontend_port " + frontend_port + " --set backend_command " + quote(backend_command)

# Export the resolved values so recipes behave consistently even when the
# invoking shell does not set Cargo paths. TMPDIR stays off small tmpfs mounts.
export CARGO_TARGET_DIR := cargo_target_dir
export CARGO_HOME := cargo_home
export TMPDIR := cargo_tmp_dir

default:
    @just --list

# Start the backend (cargo run) and frontend (vite, hot reload) in the
# background. Always safe to re-run: kills any previous instance first, so
# you never end up with two copies fighting over the same port.
dev-start profile="": _prepare-cargo _kill-stale
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p {{dev_dir}}

    # An explicit profile reprovisions; otherwise reuse whatever is already
    # there, and provision 'clean' on a first run so there is always a registry.
    if [ -n "{{profile}}" ]; then
        scripts/dev-vaults.sh "{{profile}}" "{{dev_root}}"
    elif [ ! -f "$HATCHDOOR_VAULT_REGISTRY_PATH" ]; then
        scripts/dev-vaults.sh clean "{{dev_root}}"
    else
        echo "vault profile: $(cat {{dev_dir}}/vaults-profile 2>/dev/null || echo unknown) (just dev-vaults <profile> to switch)"
    fi

    node scripts/dev-clean.mjs size-warning {{target_warn_gb}} "{{primary_checkout}}" "{{justfile_directory()}}"

    {{this_just}} _start-backend

    echo "starting frontend (npm run dev)..."
    cd frontend
    HATCHDOOR_DEV_BACKEND_PORT={{backend_port}} setsid npm run dev -- --host 0.0.0.0 --port {{frontend_port}} --strictPort > ../{{dev_dir}}/frontend.log 2>&1 &
    echo $! > ../{{dev_dir}}/frontend.pid
    cd ..

    sleep 1
    echo
    echo "backend log:  {{dev_dir}}/backend.log   (http://127.0.0.1:{{backend_port}}, compiling takes a bit)"
    echo "frontend log: {{dev_dir}}/frontend.log  (http://0.0.0.0:{{frontend_port}})"
    echo "'just dev-wait' returns once both answer, 'just dev-status' to check, 'just dev-stop' to stop"

# Rebuild the dev Vault fixtures under .dev/vaults and rewrite the registry.
# Profiles: clean (one healthy Vault), messy (healthy + pathological content +
# every degraded state), broken (degraded states only), demo (the four public
# demo-vaults/* side by side). Destroys and recreates the fixture tree, so
# never point this at a Vault you care about. A running backend is stopped
# meanwhile and started again; what it had embedded is kept (#976).
dev-vaults profile="clean": (_provision profile)

# Reprovision the profile currently in use, discarding any local edits made to
# the fixtures while poking at them. Treats a running backend as `dev-vaults`
# does.
dev-vaults-reset: (_provision "")

# Rebuild the fixtures, of the profile in use when none is named, with the
# backend away. A backend that saw them go would
# publish an index without them, and their embeddings with it (#976). It comes
# back even when the profile is refused, and stays away if it was not running.
_provision profile: _prepare-cargo
    #!/usr/bin/env bash
    set -uo pipefail
    # What else holds the port is another worktree's backend, which reads other
    # fixtures and is left alone, or one of this checkout that `dev-start` does
    # not track, such as `prod-check`. That one would see the fixtures go, and
    # is not this recipe's to stop.
    pid=$(cat "{{dev_dir}}/backend.pid" 2>/dev/null)
    running=false
    if [ -n "$pid" ] && { kill -0 -- "-$pid" || kill -0 "$pid"; } 2>/dev/null; then
        running=true
        {{this_just}} _stop-tracked backend {{backend_port}}
    else
        for holder in $(fuser {{backend_port}}/tcp 2>/dev/null); do
            if [ "$(readlink "/proc/$holder/cwd")" = "{{justfile_directory()}}" ]; then
                echo "error: a backend of this checkout that 'just dev-start' did not start is on port {{backend_port}} ('just prod-check'?); stop it first, so that it does not see the fixtures go" >&2
                exit 1
            fi
        done
    fi
    profile="{{profile}}"
    if [ -z "$profile" ]; then
        profile=$(cat "{{dev_dir}}/vaults-profile" 2>/dev/null || echo clean)
    fi
    status=0
    scripts/dev-vaults.sh "$profile" "{{dev_root}}" || status=$?
    if [ "$running" = true ]; then
        {{this_just}} _start-backend || status=$?
        echo "'just dev-wait' returns once it answers"
    fi
    exit "$status"

# Stop the tracked backend/frontend, whole process group (catches vite's
# npm -> sh -> node child chain, not just the top PID).
dev-stop: _kill-stale _stop-browser-sign-in
    @echo "stopped"

# Fails naming the half that did not answer, at once when that half is not
# running at all. The time limit is in seconds (scripts/dev-wait.mjs).
#
# Wait until the backend's health endpoint and the frontend both answer.
dev-wait seconds="600":
    @node scripts/dev-wait.mjs --backend-port {{backend_port}} --frontend-port {{frontend_port}} --dev-dir "{{dev_dir}}" "{{seconds}}"

# For a check of what the app shows while the backend is away. The frontend
# keeps running, and `just dev-status` reports the backend as not running.
#
# Stop the backend alone; `just dev-restart-backend` brings it back.
dev-stop-backend: (_stop-tracked "backend" backend_port)
    @echo "backend stopped"

# Through the same process-group handling as `dev-stop`, never a bare
# `cargo run`. Returns once the backend's health endpoint answers.
#
# Stop the backend, start it again, and wait for it. The frontend stays up.
dev-restart-backend: _require-dev-vaults _prepare-cargo (_stop-tracked "backend" backend_port)
    {{this_just}} _start-backend
    node scripts/dev-wait.mjs --only backend --backend-port {{backend_port}} --dev-dir "{{dev_dir}}"

# Returns once the note is indexed, printing its slug and its address on the
# dev frontend. <vault> is a fixture's folder (healthy, readonly), name or id.
# Refuses a path that is already there; read-only Vaults included. Add
# `--timeout <seconds>` for a Vault still building its first index
# (scripts/dev-note.mjs).
#
# Place a test note in a dev fixture Vault: <vault> <file or -> [path in the Vault].
[positional-arguments]
dev-note *args:
    @node scripts/dev-note.mjs --backend-port {{backend_port}} --frontend-port {{frontend_port}} --dev-dir "{{dev_root}}" --registry "$HATCHDOOR_VAULT_REGISTRY_PATH" "$@"

# Does the whole handshake, with an agent key it makes for the test person at its
# first use, and never prints that key. `just mcp-call -`
# reads one `<tool> <json arguments>` a line and makes them all in one
# session (scripts/mcp-call.mjs). Talks to 127.0.0.1 only.
#
# Call one MCP tool on the local dev server and print its result as JSON.
mcp-call $tool $arguments="{}":
    @node scripts/mcp-call.mjs --port {{backend_port}} "${tool}" "${arguments}"

# Answers the dev frontend's pages with the sign-in of the test person as a
# cookie, so it never passes through a tool call or a transcript. Stops by
# itself after 15 minutes (scripts/dev-browser-sign-in.mjs).
#
# Sign a test browser in to the dev app; run the line it prints in the page.
dev-browser-sign-in: _stop-browser-sign-in
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p {{dev_dir}}
    setsid node scripts/dev-browser-sign-in.mjs --port {{browser_sign_in_port}} \
        --backend-port {{backend_port}} --dev-dir "{{dev_dir}}" \
        --origin http://127.0.0.1:{{frontend_port}} --origin http://localhost:{{frontend_port}} \
        > {{dev_dir}}/browser-sign-in.log 2>&1 &
    helper=$!
    for _ in $(seq 1 25); do
        fuser {{browser_sign_in_port}}/tcp >/dev/null 2>&1 && break
        kill -0 "$helper" 2>/dev/null || break
        sleep 0.2
    done
    if ! fuser {{browser_sign_in_port}}/tcp >/dev/null 2>&1; then
        cat {{dev_dir}}/browser-sign-in.log >&2
        exit 1
    fi
    echo "open http://127.0.0.1:{{frontend_port}} in the test browser, then run this in the page:"
    echo "  await fetch('http://' + location.hostname + ':{{browser_sign_in_port}}/', { credentials: 'include' }); location.reload()"
    echo "'just dev-browser-sign-in-stop' when the check is done"

# Stop the helper `dev-browser-sign-in` started.
dev-browser-sign-in-stop: _stop-browser-sign-in
    @echo "stopped"

# For a check of the setup page or of the setup link. The next helper that
# needs a sign-in signs the test person up again (scripts/dev-person.mjs).
#
# Take everybody off the dev instance: it starts as one nobody has set up.
dev-people-reset: _require-dev-vaults _prepare-cargo (_stop-tracked "backend" backend_port)
    node scripts/dev-person.mjs reset "{{dev_dir}}"
    {{this_just}} _start-backend
    node scripts/dev-wait.mjs --only backend --nobody --backend-port {{backend_port}} --dev-dir "{{dev_dir}}"
    @echo "the setup link is in {{dev_dir}}/state/setup-link.txt"

# Start a prototype for a `needs-a-choice` ticket (#602): .dev/prototypes/<name>/
# holding each path as the dev instance draws it today, at phone, tablet and
# desktop size in light and dark, as static pages with no scripts, beside the
# stylesheet the app ships and an index. <name> is <issue>-<slug>, as in
# `just proto-new 583-vaults-unavailable /`. `just dev-start` comes first. A
# path with `?` in it is quoted. Run it again with more paths to add to it.
proto-new $name +$paths:
    #!/usr/bin/env bash
    set -euo pipefail
    # The paths are split on spaces and nothing more: a `?` or `&` in one is
    # part of the address, not a pattern.
    set -f
    node scripts/proto-new.mjs --origin http://127.0.0.1:{{frontend_port}} "${name}" ${paths}

# Serve a prototype to the LAN with caching off, and print its address. Stays
# in the foreground until stopped. <name> is a folder under .dev/prototypes/
# and nothing else, since the whole LAN can read what it serves. The port must
# be one this host lets through its firewall.
proto-serve $name $port:
    @node scripts/proto-serve.mjs "${name}" "${port}"

# By port, like the dev ports below: nothing to go stale once the helper has
# stopped by itself.
_stop-browser-sign-in:
    #!/usr/bin/env bash
    set -uo pipefail
    fuser -k -TERM {{browser_sign_in_port}}/tcp >/dev/null 2>&1 || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        fuser {{browser_sign_in_port}}/tcp >/dev/null 2>&1 || break
        sleep 0.2
    done

_prepare-cargo:
    @mkdir -p "$CARGO_TARGET_DIR" "$TMPDIR"

# Kill whatever dev-start is tracking, plus anything else bound to our dev
# ports even if it predates this system (e.g. a server started by hand).
_kill-stale: (_stop-tracked "backend" backend_port) (_stop-tracked "frontend" frontend_port)

# One half: the whole process group of the tracked pid (catches vite's
# npm -> sh -> node child chain, and the binary under `cargo run`), then
# whatever else holds the port. TERM first; KILL only for what is still
# there after five seconds. The pid file goes, so `dev-status` tells the truth.
_stop-tracked name port:
    #!/usr/bin/env bash
    set -uo pipefail
    pidfile="{{dev_dir}}/{{name}}.pid"
    if [ -f "$pidfile" ]; then
        pid=$(cat "$pidfile")
        alive() { kill -0 -- "-$pid" 2>/dev/null || kill -0 "$pid" 2>/dev/null; }
        if alive; then
            echo "stopping tracked {{name}} (pid $pid)"
            kill -s TERM -- "-$pid" 2>/dev/null || kill -s TERM "$pid" 2>/dev/null || true
            for _ in $(seq 1 25); do
                alive || break
                sleep 0.2
            done
            if alive; then
                echo "{{name}} ignored TERM for five seconds, killing it"
                kill -s KILL -- "-$pid" 2>/dev/null || kill -s KILL "$pid" 2>/dev/null || true
            fi
        fi
        rm -f "$pidfile"
    fi
    fuser -k -TERM {{port}}/tcp >/dev/null 2>&1 || true
    for _ in $(seq 1 25); do
        fuser {{port}}/tcp >/dev/null 2>&1 || break
        sleep 0.2
    done
    if fuser {{port}}/tcp >/dev/null 2>&1; then
        echo "something still holds port {{port}} after five seconds, killing it"
        fuser -k -KILL {{port}}/tcp >/dev/null 2>&1 || true
    fi

# Before anything is stopped: a backend with no registry to read cannot
# come back.
_require-dev-vaults:
    #!/usr/bin/env bash
    if [ ! -f "$HATCHDOOR_VAULT_REGISTRY_PATH" ]; then
        echo "error: there are no dev Vault fixtures yet; 'just dev-start' makes them and starts both halves" >&2
        exit 1
    fi

# The backend half of `dev-start`, in its own process group and tracked by
# pid, so `_stop-tracked` can stop all of it.
_start-backend: _prepare-cargo
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p {{dev_dir}} "{{dev_people}}"
    places=$(node --disable-warning=ExperimentalWarning scripts/dev-index.mjs "{{dev_root}}")
    { read -r index; read -r settings; } <<<"$places"
    node scripts/dev-person.mjs own "{{dev_dir}}"
    echo "starting backend ({{backend_command}})..."
    PORT={{backend_port}} VAULT_PATH="{{dev_vault_mount}}" HATCHDOOR_PEOPLE_PATH="{{dev_people}}" \
        HATCHDOOR_CACHE_DB="$index" HATCHDOOR_SETTINGS_FILE="$settings" \
        setsid {{backend_command}} > {{dev_dir}}/backend.log 2>&1 &
    echo $! > {{dev_dir}}/backend.pid

# Check what's running and how big the build cache has grown.
dev-status:
    #!/usr/bin/env bash
    set -uo pipefail
    for name in backend frontend; do
        pidfile="{{dev_dir}}/${name}.pid"
        if [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null; then
            pid=$(cat "$pidfile")
            started=$(ps -o lstart= -p "$pid" 2>/dev/null | xargs)
            echo "${name}: running (pid $pid, started $started)"
        else
            echo "${name}: not running"
        fi
    done
    if fuser {{browser_sign_in_port}}/tcp >/dev/null 2>&1; then
        echo "browser-sign-in: running (just dev-browser-sign-in-stop to stop)"
    fi
    if [ -d "$CARGO_TARGET_DIR" ]; then
        echo "cargo target dir ($CARGO_TARGET_DIR): $(du -sh "$CARGO_TARGET_DIR" 2>/dev/null | cut -f1)"
    fi

# Reclaim space in the cargo target dir. Next build will be a full rebuild.
# A folder outside the checkout may hold other projects' output too, so there
# only this workspace's goes (scripts/dev-clean.mjs).
dev-clean: _prepare-cargo
    node scripts/dev-clean.mjs clean "{{primary_checkout}}" "{{justfile_directory()}}"

# The checks to run before a pull request: the repository's own scripts,
# formatting, lints for both the shipped and the all-features build, the
# backend tests once, and the frontend. Skips the tests that load real model
# weights. See CONTRIBUTING.md.
#
# A branch that changed only documentation runs the script checks alone; one
# that also edited manual pages adds the tests that read the manual. A tree
# that already passed is not checked again. The first line names the mode
# (scripts/check-mode.mjs).
#
# The test lines drop HATCHDOOR_VAULT_REGISTRY_PATH, which this file exports
# for the dev server: the tests must see the deployed default, not .dev/.
check: _prepare-cargo
    #!/usr/bin/env bash
    set -euo pipefail
    status=0
    plan=$(node scripts/check-mode.mjs start) || status=$?
    if [ "$status" -eq 10 ]; then exit 0; fi
    if [ "$status" -ne 0 ]; then exit "$status"; fi
    read -r mode tree <<<"$plan"
    {{just_executable()}} _check-scripts
    if [ "$mode" = full ]; then
        {{just_executable()}} _check-static
        env -u HATCHDOOR_VAULT_REGISTRY_PATH cargo test --all --features eval
        {{just_executable()}} _check-frontend
    elif [ "$mode" = manual ]; then
        {{just_executable()}} _check-manual
    fi
    node scripts/check-mode.mjs record "$mode" "$tree"

# Everything `check` covers, plus the backend tests in the exact configuration
# a deployment ships and the tests that load real model weights (the first run
# downloads them from Hugging Face).
check-full: _check-scripts _check-static && _check-frontend
    env -u HATCHDOOR_VAULT_REGISTRY_PATH cargo test --all
    env -u HATCHDOOR_VAULT_REGISTRY_PATH cargo test --all --all-features

# Seconds, so they run first: the module map's structural coverage, the
# docs-freshness table, and the tests of everything under scripts/. Those
# tests build fixtures under TMPDIR, which _prepare-cargo creates.
_check-scripts: _prepare-cargo
    node scripts/check-module-map.mjs
    node scripts/check-docs-freshness.mjs --validate-table
    node --test scripts/*.test.mjs

# The tests that read the manual's text. `check` runs them for a branch that
# edits manual pages, and `release-prepare` for such a fix on a bump branch.
_check-manual: _prepare-cargo
    #!/usr/bin/env bash
    set -euo pipefail
    mapfile -t rust < <(node scripts/check-mode.mjs manual-tests rust)
    mapfile -t front < <(node scripts/check-mode.mjs manual-tests frontend)
    env -u HATCHDOOR_VAULT_REGISTRY_PATH cargo test --features eval --lib -- "${rust[@]}"
    cd frontend && npx vitest run "${front[@]}"

_check-static: _prepare-cargo
    cargo fmt --all -- --check
    cargo clippy --all-targets -- -D warnings
    cargo clippy --all-targets --all-features -- -D warnings

_check-frontend:
    cd frontend && npm run format:check
    cd frontend && npm run lint
    cd frontend && npm run typecheck
    cd frontend && npm test
    cd frontend && npm run build

# Exits non-zero so the review cannot be skipped silently. Pass a different
# base with `just docs-freshness main`. Also fails when shipped code changed
# with no CHANGELOG.md edit and no `Changelog: none, <reason>` trailer.
#
# Before merging into development: are the user-vault notes and changelog fresh?
docs-freshness base="development":
    node scripts/check-docs-freshness.mjs --base '{{base}}'

# Only run this after actually reading the notes it named. It does not waive
# a missing changelog entry.
#
# Record that the documentation freshness review happened.
docs-freshness-ack base="development":
    node scripts/check-docs-freshness.mjs --base '{{base}}' --acknowledge

# Opens pull requests and a draft release; never merges. Re-run it after the
# version-bump pull request merges to open the release pull request. See
# ADR-36.
#
# Prepare a release: bump the version, then open the release pull request.
release-prepare version:
    node scripts/release-prepare.mjs '{{version}}'

# Run only after the maintainer approved the release title and notes in this
# session. Needs HATCHDOOR_RELEASE_HOOK, exported or set in .release.env;
# re-run it to resume after a failure.
# See ADR-36.
#
# Publish a release: merge, tag, build images, publish, deploy.
release-publish version:
    node scripts/release-publish.mjs '{{version}}'

# Takes minutes, so it runs at release and on demand, never in `check`.
# Without an image it builds localhost/hatchdoor-smoke:latest from this
# checkout. See scripts/smoke-install.sh and CONTRIBUTING.md.
#
# Build with Docker, then follow the README Quick Start in rootless Podman.
smoke-install image="": _prepare-cargo
    scripts/smoke-install.sh {{ if image == "" { "" } else { quote(image) } }}

# Needs the dev server up (`just dev-start`, then `just dev-wait`). Restarts
# the backend once per write posture and again at the end. Takes minutes, so
# it runs at release and on demand, never in `check`. See
# docs/maintenance/mcp-conformance-run.md and scripts/conformance.mjs.
#
# Run the MCP conformance suite against the dev server and write the evidence.
conformance:
    node scripts/conformance.mjs --port {{backend_port}}

# Build the real frontend bundle and serve it from the backend on one port -
# exactly what production runs. Foreground; Ctrl+C to stop. No hot reload.
prod-check: _prepare-cargo
    #!/usr/bin/env bash
    set -euo pipefail
    echo "building frontend..."
    (cd frontend && npm run build)
    mkdir -p "{{dev_people}}"
    places=$(node --disable-warning=ExperimentalWarning scripts/dev-index.mjs "{{dev_root}}")
    { read -r index; read -r settings; } <<<"$places"
    node scripts/dev-person.mjs own "{{dev_dir}}"
    echo "starting backend in foreground (serves frontend/dist) - Ctrl+C to stop"
    PORT={{backend_port}} VAULT_PATH="{{dev_vault_mount}}" HATCHDOOR_PEOPLE_PATH="{{dev_people}}" \
        HATCHDOOR_CACHE_DB="$index" HATCHDOOR_SETTINGS_FILE="$settings" cargo run
