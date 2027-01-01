<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hatchdoor-wordmark-dark.png">
    <img src="assets/hatchdoor-wordmark.png" alt="Hatchdoor" width="340">
  </picture>
</p>

<p align="center">
  <a href="https://hatchdoor.battercloud.cc"><img alt="Live demo" src="https://img.shields.io/badge/live_demo-hatchdoor.battercloud.cc-e4572e"></a>
  <a href="https://docs-hatchdoor.battercloud.cc"><img alt="Documentation" src="https://img.shields.io/badge/docs-docs--hatchdoor.battercloud.cc-6f42c1"></a>
  <a href="https://hub.docker.com/r/battermanz/hatchdoor"><img alt="Docker Hub" src="https://img.shields.io/docker/v/battermanz/hatchdoor?sort=semver&label=docker%20hub&color=2496ed"></a>
  <a href="https://github.com/BatterWorks/Hatchdoor/blob/main/Dockerfile"><img alt="Rootless and distroless image" src="https://img.shields.io/badge/image-rootless_%26_distroless-2ea44f"></a>
  <a href="LICENSE"><img alt="License: AGPL-3.0" src="https://img.shields.io/badge/license-AGPL--3.0-blue"></a>
</p>

# Hatchdoor

**Self-host your Obsidian vaults: a web UI for you, MCP for your AI agents.
No Obsidian, no plugins required.**

Hatchdoor reads your vault directly from disk, and any folder of Markdown
notes works. No Local REST API plugin, no desktop app that has to stay
running. Browse, search, and edit your notes in a fast web UI, and point a
Model Context Protocol (MCP) client like Claude, Claude Code, Codex, Cursor,
or Hermes at the same vault so your agent can read, search (keyword and
semantic), create, edit, move, and link notes. One server manages as many
vaults as you give it, every write goes through the same atomic vault
operations the UI uses, with optimistic concurrency and optional automatic
git commit-and-push. The web UI and your agents are two front doors to one
vault.

Your Markdown files stay the source of truth. Hatchdoor builds a disposable
SQLite read model for fast browsing, links, backlinks, keyword search, semantic
search, graph data, and metadata. If the cache is deleted, Hatchdoor rebuilds it
from the vault.

Hatchdoor was built with AI coding agents, primarily Claude Code and Codex,
under close human review, with tests and a documented safety model.

<p align="center">
  <a href="https://hatchdoor.battercloud.cc">
    <img src="assets/screenshots/hero-light.png" width="900"
      alt="Hatchdoor editing a note: vault explorer on the left, the live editor in the centre with its formatting toolbar over a selected phrase, and an on-this-page outline on the right">
  </a>
</p>

<p align="center">
  <b><a href="https://hatchdoor.battercloud.cc">&#9654;&nbsp; Try the live demo</a></b>, a read-only public vault, or
  read the <b><a href="https://docs-hatchdoor.battercloud.cc">user documentation</a></b> for setup and usage guides.
</p>

<details>
<summary><b>Contents</b></summary>

- [What You Get](#what-you-get)
- [Screenshots](#screenshots)
- [Who It Is For](#who-it-is-for)
- [How Hatchdoor Compares](#how-hatchdoor-compares)
- [What Is Next](#what-is-next)
- [Quick Start With Docker](#quick-start-with-docker)
- [Data And Safety Model](#data-and-safety-model)
- [Configuration](#configuration)
- [MCP Agent Access](#mcp-agent-access)
- [Versioning and Git Sync](#versioning-and-git-sync)
- [Running Without Docker](#running-without-docker)
- [Troubleshooting](#troubleshooting)
- [Security Notes](#security-notes)
- [Development](#development)
- [Project Docs](#project-docs)
- [License](#license)

</details>

## What You Get

- A web UI for browsing folders and Markdown notes.
- Native multi-vault: one instance serves several vaults, each with its own
  source, git sync, and agent scope.
- Clean note URLs at `/v/<vault-id>/n/<slug>`.
- Obsidian-style wikilinks for `[[Note]]`, `[[Folder/Note]]`, and
  `[[Note|Alias]]`, and Markdown links to `.md` files, both kept up to date
  through renames and moves. New links follow each vault's own link style.
- Saved queries: a fenced `base` block in Obsidian's Bases syntax draws a live
  table of the notes it selects, for people and agents alike.
- Markdown rendering with GitHub-flavored Markdown, math, Mermaid diagrams,
  frontmatter, images, attachments, and broken-link styling.
- Keyword search and semantic search.
- Recent notes, backlinks, outbound links, stats, and graph views.
- A live editor in the browser when the vault mount is writable: the note opens
  ready to type in, Markdown syntax shows only on the line you are on, and
  edits save by themselves. It works the way Obsidian's Live Preview does.
- Attachment uploads, local asset serving, and inline previews for linked PDF
  vault assets.
- A first-class MCP server so AI agents can read, search, create, edit, and link
  notes with the same safety as the UI, rename or delete a tag across a whole
  vault in one checked operation, and move attachments of any size through
  short-lived download and upload links.
- Agent reads sized for a context window: compact search hits, an outline of a
  long note and just the sections asked for, and an exact-string search that
  counts every occurrence.
- A setup checklist on a fresh install that goes from an empty instance to an
  agent searching your notes, with a folder picker in place of container paths.
- The manual built into the app: Help beside whatever you are doing, the same
  pages for agents through `read_docs` and `search_docs`, and as plain Markdown
  at `/docs/` on every instance.
- Optional automatic git commits and pushes for Hatchdoor writes, each commit
  naming where its changes came from (the web UI, a named agent, or an outside
  edit), with sync conflicts resolved on your Git host through a recovery
  branch.
- PWA assets and service worker caching for common read paths.
- Distroless, rootless container image (no shell, runs as `nonroot`) that
  deploys with either Docker or Podman.

## Screenshots

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/graph-light.png" width="100%" alt="Interactive knowledge graph of notes, links, and tags">
      <p align="center"><sub><b>Knowledge graph</b>: notes, links, and tags</sub></p>
    </td>
    <td width="50%" valign="top">
      <img src="assets/screenshots/search-light.png" width="100%" alt="Search results with snippets for a natural-language query">
      <p align="center"><sub><b>Semantic + keyword search</b></sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="assets/screenshots/hero-dark.png" width="100%" alt="Note view rendered in dark mode">
      <p align="center"><sub><b>Dark mode</b></sub></p>
    </td>
    <td width="50%" valign="top" align="center">
      <img src="assets/screenshots/mobile-light.png" width="260" alt="Responsive mobile layout on a phone">
      <p align="center"><sub><b>Responsive &amp; installable (PWA)</b></sub></p>
    </td>
  </tr>
</table>

## Who It Is For

Hatchdoor is useful if you have a folder of Markdown notes and want a private
web interface for them.

It is beginner-friendly enough to run with Docker Compose, but it also includes
advanced features for people who want agent access, git-backed vault sync,
semantic search, and local development.

Hatchdoor is not a hosted sync service, not a multi-user collaboration platform,
and not a replacement for Obsidian. It is a self-hosted companion for a Markdown
vault you control.

## How Hatchdoor Compares

Tools for agents working with Obsidian vaults include Obsidian's own tools
and third-party bridges. If you live inside the Obsidian app and want the
smallest possible bridge to it, the plugin-based tools are fine. Hatchdoor is
for when you want the vault served independently of Obsidian: from a homelab
box, for browsers and agents at once, across more than one vault.

| | Hatchdoor | [mcp-obsidian](https://github.com/MarkusPfundstein/mcp-obsidian) | [Local REST API](https://github.com/coddingtonbear/obsidian-local-rest-api) | [Basic Memory](https://github.com/basicmachines-co/basic-memory) | [OpenKnowledge](https://github.com/inkeep/open-knowledge) |
|---|---|---|---|---|---|
| What it is | Self-hosted vault server: web UI + MCP | MCP bridge to the REST plugin | The REST plugin itself | AI memory over local Markdown, MCP-first | WYSIWYG Markdown editor with side-by-side AI |
| Works without Obsidian installed | ✅ reads the vault from disk | ❌ needs Obsidian + plugin running | ❌ runs inside Obsidian | ✅ | ✅ own editor |
| Web UI for humans | ✅ self-hosted, [live demo](https://hatchdoor.battercloud.cc) | ❌ | ❌ | Paid cloud app | ✅ desktop + local web app |
| Serves multiple vaults | ✅ one server, per-vault git sync | ❌ | ❌ | ✅ projects | ❌ one folder per instance |
| Write safety for agent edits | Atomic writes, optimistic concurrency | Via plugin REST API | — | Overwrite guards | — |
| Deploys as a service | ✅ Docker/Podman, rootless, sign-in per person | ❌ desktop-bound | ❌ | ❌ local process (cloud is paid) | ❌ local CLI app |

Obsidian also offers its own agent tooling. [Obsidian CLI](https://help.obsidian.md/cli)
reads, searches and edits notes through the desktop app, which must be running.
[Obsidian Headless](https://help.obsidian.md/headless) runs Obsidian Sync and
Obsidian Publish without the desktop app, but does not itself serve the vault.
The [obsidian-skills repository](https://github.com/kepano/obsidian-skills)
teaches agents Obsidian Markdown, Bases, JSON Canvas and the CLI. Hatchdoor
serves the vault from a server with a web UI and MCP, without Obsidian installed.

Basic Memory and OpenKnowledge are good projects solving adjacent problems
(agent memory, an AI-native editor). Hatchdoor overlaps them only where your
notes are a vault you want served: one always-on service, for browsers and
agents at once.

## What Is Next

The next large release, v3, lets several people share one instance. On this
branch each person already signs in as themselves and opens only the vaults they
own or that were shared with them, with admins who manage the rest. A household
or a small team can then run one Hatchdoor instead of one per person.

Each agent has a key of its own there, which opens no more than its person can.
The released 2.x versions assume a single trusted user.

Two other things are wanted but not slotted to a version yet:

- **Agent provenance and undo.** Which agent changed a note, a before/after diff
  beside the commit it produced, and one-click revert. Today git is the whole
  answer: each commit names the agent that made it, but reading a commit log is
  not the same as seeing what an agent did to your note.
- **Vault integrity checks.** Agents can already list a Vault's broken links,
  isolated notes and dead ends with `find_link_problems`. Still to come: layer
  markers whose declaration has vanished, and the same checks in the Web UI.

The [product roadmap](docs/roadmap/product-roadmap.md) has the full set of
workstreams and where each one stands.

## Quick Start With Docker

Have an AI agent with a terminal, such as Claude Code or Codex? Give it this
one line and it installs Hatchdoor for you, asking a few questions first:

```text
Read https://hatchdoor.battercloud.cc/docs/deploy.md and install Hatchdoor for me.
```

To do it by hand, follow the steps below.

### 1. Requirements

You need:

- Docker and Docker Compose (Podman and `podman compose` also work)
- A Markdown vault folder, or an empty folder if you want to start from nothing

### 2. Create Your Config

Copy the example environment file:

```bash
cp .env.example .env
```

The defaults mount an empty `vault` folder beside the Compose file. To use an existing vault, uncomment its host path in `.env`:

```env
HOST_VAULT_PATH=/absolute/path/to/your/markdown-vault
```

What these mean:

- `HOST_VAULT_PATH` is your Markdown vault on the host machine.
- `HOST_CACHE_PATH`, `HOST_STATE_PATH`, `HOST_PEOPLE_PATH`, and
  `HOST_MODELS_PATH` are optional host-side locations for the generated cache,
  the authoritative Vault registry, the people folder, and downloaded models;
  Compose defaults them beside the project.
- The people folder gets one folder per person. The Vaults they add by name or
  from a Git address are in it, so back it up like your notes.

Before the first start, create the data folders and hand them to the image's
numeric `nonroot` user. Docker otherwise creates a missing bind source as root,
and Hatchdoor cannot write its cache, its Vault registry or its model:

```bash
mkdir -p data/cache data/state models people
chmod 700 data/cache data/state models people
sudo chown -R 65532:65532 data models people
```

For rootless Podman, use
`podman unshare chown -R 65532:65532 data models people` instead of
`sudo chown`. Apply the same ownership rule to a custom `HOST_CACHE_PATH`,
`HOST_STATE_PATH`, `HOST_PEOPLE_PATH` or `HOST_MODELS_PATH`.

Do not add ordinary Settings values to `.env`: an unset value can be changed
live in Settings. See [Configuration](#configuration) for the few deployment
values that always remain environment-only.

### 3. Start Hatchdoor

```bash
docker compose up -d
```

The first start writes a one-time setup link to a file, readable by
Hatchdoor's own user only, and the log names that file. Read the link:

```bash
sudo cat data/state/setup-link.txt
```

Open it in your browser, choose a sign-in name and a password, and scan the
code it shows with an authenticator app on your phone. That makes you the first
admin and signs you in; every later sign-in asks for a six-digit code from that
app too. The link works once, for 24 hours; this
prints a fresh one:

```bash
docker compose exec hatchdoor /app/hatchdoor --setup-link
```

From then on, open `http://localhost:42824` and sign in.

### 4. Choose Your Search Model

Hatchdoor images include no model weights. On first launch, before it
downloads anything, Hatchdoor asks you to pick one: **Gemma** (multilingual,
recommended, requires accepting its terms) or **Nomic Embed Text v1.5**
(English-only, no terms to accept). Either way the model and its acceptance
receipt stay in `HOST_MODELS_PATH` and persist across restarts, and
Hatchdoor sends no vault content anywhere. Vault features stay unavailable
until setup finishes.

If you already run a model server such as Lemonade Server or Ollama, you can
name it in `.env` with `HATCHDOOR_SEARCH_MODEL_URL` and
`HATCHDOOR_SEARCH_MODEL_NAME` instead, and Hatchdoor skips the choice and the
download. Every note and every search is then sent to that server, and
Hatchdoor has not tested that model's search quality. See the settings
reference in the manual.

A fresh install has no Vaults. Once the model is ready it opens on the **Set up
Hatchdoor** checklist: add your notes folder as a Vault, connect your agent, and
try a search. The **?** button in the top bar opens Help, the manual for the
version you are running.

### 5. Container Image And Paths

The image is published on [Docker Hub](https://hub.docker.com/r/battermanz/hatchdoor):

```text
battermanz/hatchdoor:latest          # also version tags, e.g. 2.12.1
```

The runtime image is **distroless and rootless**. It is built on
`gcr.io/distroless/cc-debian13:nonroot`, ships no shell or package manager, and
runs as an unprivileged `nonroot` user. Hatchdoor also runs unchanged under
Podman (rootless included), from the same image and tags; swap `docker` /
`docker compose` for `podman` / `podman compose`. The old `podman-latest` and
`podman-<version>` tags stopped at 2.11.0 and get no new versions: drop the
`podman-` prefix from an `image:` line that still has it.

Docker Compose mounts:

| Container path | Purpose |
| --- | --- |
| `/data/vault` | Markdown vault, source of truth |
| `/data/cache` | Generated SQLite cache |
| `/data/state` | The Vault list, the people and their keys, the settings, and copies for going back to an older version. Back it up. |
| `/data/people` | One folder per person, for the Vaults they add by name or from a Git address. Back it up. |
| `/models` | Downloaded search model and local Gemma terms receipt |

## Data And Safety Model

Hatchdoor is designed around a simple rule: your Markdown vault is the source of
truth.

- Markdown files live in each Vault's own folder, as recorded in the Vault
  registry. `VAULT_PATH` is not that location: it is the folder Hatchdoor can
  see, and nothing in it becomes a Vault until you add one. A fresh install
  starts with no Vaults.
- Vault identities and source definitions live in `/data/state/vaults.json`.
  A Vault's Git HTTPS credential is stored there too, so the file is created
  with `0600` permissions on Unix and belongs in a backup you treat as secret.
  The API never returns it: a Vault reports only `credential_configured`, and
  an edit that means to keep a stored secret says so with `https_credentials:
  {"action": "keep"}` rather than resending it.
- SQLite is a generated cache and can be rebuilt.
- The SQLite cache should live outside the vault.
- Hatchdoor scans `.md` files under the vault while excluding built-in and
  configured noise paths (including `.hatchdoor-trash`).
- Delete actions move notes, and the assets kept inside their own folder, into `.hatchdoor-trash`.
  Links to a deleted note stay as written. In the web app, Undo brings the note back
  until you dismiss the notice or Hatchdoor restarts.
- Archive actions move notes under `HATCHDOOR_ARCHIVE_PREFIX`.
- Browser write actions are available only when the vault is writable.
- MCP is disabled by default.
- Each agent needs an agent key, which a person makes for it.
- Versioning is off by default; it can keep local Git history or safely sync an
  existing remote.

A single-Vault deployment from 2.4.x or earlier cannot upgrade to this version
directly: upgrade it to a 2.5.0 to 2.7.x release first, which moves its Vault
into the registry. Hatchdoor refuses to start on such an install rather than
opening it empty. See the [legacy single-Vault upgrade
guide](docs/migrations/legacy-single-vault.md).

Hatchdoor never writes example notes into a Vault folder. An empty folder opens as an empty Vault until you add Markdown files to it.

For write access: browser writes, MCP writes, attachment uploads, and git sync
all require the vault mount, cache directory, and state directory to be
writable by the container's non-root runtime user. Read-only browsing works
with a read-only vault mount as long as the cache and state directories stay
writable. If write features are unexpectedly disabled, check those mount
permissions.

Hatchdoor doesn't require any particular vault layout — PARA, Zettelkasten,
Andrej Karpathy's [LLM wiki
pattern](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f),
or none of the above all work. The [user
documentation](https://docs-hatchdoor.battercloud.cc) compares them, and [How
to run an LLM wiki in
Hatchdoor](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/how-to-run-an-llm-wiki-in-hatchdoor)
walks through the layer-based setup (raw sources on a separate
`.hatchdoor-layer`, default surface for the curated wiki).

## Configuration

Copy `.env.example` to `.env`. Its values are all commented out: Docker Compose
and Hatchdoor supply the ordinary defaults, and Settings owns live server
configuration. A non-empty value for a server-wide Settings key in `.env` is
an intentional **environment pin**: it wins over the saved Settings value for
that process, and shows as **Set in .env** in Settings until the pin is
removed and the container restarts. Vault definitions themselves are managed
per Vault through Settings, the HTTP API, or MCP, not through `.env`.

Three defaults worth knowing before you deploy:

- The web app and the HTTP API need a sign-in, also from the server's own
  computer. Until somebody has finished the setup, the app shows a page that
  says it isn't set up yet. The manual and the health checks are open, and
  agents use an agent key each. No variable holds a sign-in password.
- Plain HTTP works at home and over a VPN, and is refused from anywhere else.
  To reach Hatchdoor from the internet, put a reverse proxy or tunnel that adds
  HTTPS in front, and name its address in `HATCHDOOR_TRUSTED_PROXY`.
  [How to put Hatchdoor on the internet](docs/user-vault/02%20Guides/How%20to%20put%20Hatchdoor%20on%20the%20internet.md)
  has recipes for Caddy, nginx, Traefik, Nginx Proxy Manager, a Cloudflare
  Tunnel and Tailscale.
- `HATCHDOOR_DEMO_MODE=true` runs a read-only, unauthenticated instance for
  public browsing. Visitors get the notes of every vault, or look around the
  whole app as one person you pick. It has no rate limiting of its own (search embeds every
  query, note downloads bundle attachments in memory), so put a
  rate-limiting reverse proxy in front before exposing it publicly.
  A demo can count its visits with Umami: set `HATCHDOOR_DEMO_UMAMI_SCRIPT`
  to the script's address and `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID` to the website
  ID Umami gave the site. Both are needed. Outside demo mode Hatchdoor ignores
  them, and a regular install never loads an outside script.

One optional setting is left out of `.env.example` on purpose:
`HATCHDOOR_USAGE_REPORT_ENABLED`. It is telemetry, and it is off unless you
turn it on, in **Settings** under **Usage report** or by setting it to `true`
in `.env`. On, Hatchdoor sends its maintainer one small report a day of how
the install is set up, and nothing about your notes, to decide which platforms
to test and which parts of Hatchdoor people rely on. [Usage report
reference](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/usage-report-reference)
lists every field.

Every deployment variable, every live Settings-editable value, layer and
exclusion rules, and how the search index and cache work are documented in
full in [Settings and environment variables
reference](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/settings-and-environment-variables-reference)
and [The layer
system](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/the-layer-system).

## MCP Agent Access

The embedded MCP endpoint is disabled by default, at `http://127.0.0.1:42824/mcp`.
An admin turns it on in **Settings → Agent access (MCP)**. Each agent then gets
an agent key, which a person makes under **Settings → Your sign-in and agent
keys**. The key works for that person: it reaches the Vaults they can reach, or
only the ones they picked, and never does more there than they can. It starts at
read; let it change notes only once you trust what the agent will do. Changes
apply to the next MCP request, no restart required.

Full client setup (Claude Code, Codex, OpenClaw, Hermes), the Vault-scope
contract every tool call needs, and the attachment-upload paths are in
[Connect your
agent](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/connect-your-agent)
and [MCP tools
reference](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/mcp-tools-reference).

## Versioning and Git Sync

Versioning is configured per Vault, not per server: choose No Git, Local
history, Pull-only, or Two-way on that Vault's Settings page. Merge conflicts
are always kept for human resolution; Hatchdoor never force-checks out over
uncommitted manual vault edits.

Git sync has a limit of 2 GiB per file. A Two-way Vault leaves new or changed
files that large on disk and syncs the rest. A fresh download can fail even
if you deleted the file later, because Git downloads the history too.

See [How to set up a Git-backed
Vault](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/how-to-set-up-a-git-backed-vault)
for setup, and
[`docs/migrations/legacy-single-vault.md`](docs/migrations/legacy-single-vault.md)
if you're upgrading a pre-registry single-Vault deployment.

## Running Without Docker

If [`just`](https://github.com/casey/just) is installed, `just dev-start` builds
on top of the manual steps below to also track PIDs and prevent duplicate
servers or stale build-cache directories from piling up; `just dev-stop` shuts
both down cleanly, and `just --list` shows the rest (`dev-status`,
`dev-clean`, `prod-check`). See the `justfile` for what each recipe does. Build
artifacts are shared through the primary checkout across linked worktrees;
explicit `CARGO_TARGET_DIR`, `CARGO_HOME`, and `HATCHDOOR_TMPDIR` values can
override the portable defaults. In a build folder outside the checkout, which
other projects may share, `just dev-clean` removes only Hatchdoor's own output.

Otherwise, build the frontend once:

```bash
cd frontend
npm ci
npm run build
cd ..
```

Run the backend:

```bash
cargo run
```

The backend builds with the newest stable Rust: `rust-toolchain.toml` names
the `stable` channel rather than a version, so run `rustup update stable` first
when your copy is older.

Development and test builds keep only file names and line numbers as debug
information for the Rust code (`debug = "line-tables-only"` in `Cargo.toml`),
which is what a backtrace needs. To step through the code in a debugger, build
with everything for that run: `CARGO_PROFILE_DEV_DEBUG=full cargo run`. The
first such build compiles the dependencies again too.

By default, local source runs bind to `127.0.0.1:42824` and start with no
Vaults. Add one in Settings, or with `POST /api/v1/vaults`. For a ready-made
set of development Vaults, use `just dev-start` instead (see `AGENTS.md`); its
backend listens on `127.0.0.1:24824`.

For frontend dev mode:

```bash
# terminal 1
cargo run

# terminal 2
cd frontend
npm run dev
```

The first-run model choice also applies to local development. Hatchdoor stores
models in `./models` by default, so no model-prefetch command is required.

## Troubleshooting

### The browser says "This Hatchdoor isn't set up yet"

Nobody has opened the setup link. It is in `data/state/setup-link.txt` on the
server; `docker compose exec hatchdoor /app/hatchdoor --setup-link` prints a
fresh one, and the one in that file then no longer works. On an install that
comes from 2.x, the old web token opens the setup page too, until somebody has
finished the setup.

### You forgot your password or lost your phone

For a forgotten password, ask an admin for a reset link. For a lost phone, ask
them to remove your authenticator code. If you are the only admin, run
`docker compose exec hatchdoor /app/hatchdoor --reset-link <your sign-in name>`
on the server and open the link it prints. See
[How to get back in when you are locked out](docs/user-vault/02%20Guides/How%20to%20get%20back%20in%20when%20you%20are%20locked%20out.md).

### The app opens with no Vaults, or your notes folder is not in the list

A fresh install has no Vaults until you add one: choose **Add your notes** on the setup checklist, or **Settings** → **Add a Vault**. If the folder list is empty or your folder is missing from it, the container almost always mounted an empty directory. Check that `HOST_VAULT_PATH` in `.env` is not a typo and that no stale Docker volume shadows the mount.

For write permission issues, MCP `401`/`403`, git sync problems, and more, see
[How to troubleshoot common
problems](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/how-to-troubleshoot-common-problems)
in the user documentation. Every HTTP endpoint is documented in [HTTP API
reference](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/http-api-reference).

## Security Notes

- Choose a password nobody could guess; a few words in a row work well.
- Back up `data/state`, `people` and your notes folders. The state
  folder says who can sign in and who opens which vault, and it holds readable
  secrets such as Git tokens. Keep it private, and encrypt a copy that leaves
  your house.
- To reach Hatchdoor from the internet, put HTTPS in front of it and name the
  proxy or tunnel that adds it. [How to put Hatchdoor on the
  internet](docs/user-vault/02%20Guides/How%20to%20put%20Hatchdoor%20on%20the%20internet.md)
  says how, and what protects an instance that anyone can reach.
- Use `HATCHDOOR_DEMO_MODE=true` only for browse-only public test instances.
- Keep MCP disabled unless you need it.
- Treat MCP write mode as powerful: it can create, edit, move, delete, and
  import content.
- Keep the SQLite cache outside the vault.
- Keep `.env` out of git.
- Review Docker volume paths before starting the container.
- Hatchdoor can't be embedded in another page, such as a dashboard tile or a
  Home Assistant iframe panel. Every response carries `X-Frame-Options: DENY`
  and a `Content-Security-Policy` with `frame-ancestors 'none'`, so a malicious page
  cannot load it in a hidden frame and trick you into clicking its buttons
  (clickjacking). Open it in its own tab instead.

## Development

Backend checks:

```bash
cargo fmt --check
CARGO_BUILD_JOBS=1 cargo clippy --all-targets -- -D warnings
CARGO_BUILD_JOBS=1 cargo test
```

Frontend checks:

```bash
cd frontend
npm run format:check
npm run typecheck
npm run lint
npm test
npm run build
```

`just release-prepare` and `just release-publish` cut a release and publish its Docker images; see the [release runbook](docs/maintenance/release-runbook.md). A release needs the maintainer's build machine and credentials, so contributors cannot cut one. To build an image locally, see [container build targets and Cargo caching](docs/development/container-builds.md).

## Project Docs

- [User documentation](https://docs-hatchdoor.battercloud.cc): setup, configuration,
  and day-to-day usage guides for running Hatchdoor, hosted in a Hatchdoor
  vault itself. Its source is [`docs/user-vault`](docs/user-vault), and every
  install carries the same pages for its own version, in Help and at `/docs/`.
- [Live demo](https://hatchdoor.battercloud.cc): a public, read-only instance
  with four example vaults.
- [Changelog](CHANGELOG.md) and
  [releases](https://github.com/BatterWorks/Hatchdoor/releases): what changed in
  each version.
- [Documentation index](docs/README.md): architecture, collaboration, roadmap,
  research, maintenance, and historical records.
- [Product roadmap](docs/roadmap/product-roadmap.md): draft overall product direction
  and the workstreams it breaks into.
- [Design system](docs/design/design-system.html): visual tokens, component patterns,
  layout rules, and interaction states used by the frontend.
- [Semantic search strategy](docs/adr/semantic-search-strategy.md): decision
  record for shipping pure semantic search instead of hybrid retrieval or a
  cross-encoder reranker in the runtime path.

## License

Hatchdoor is licensed under the GNU Affero General Public License v3.0 only.
See [LICENSE](LICENSE).

Third-party material — bundled icons, and the embedding models downloaded at
runtime — is recorded in [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md).
