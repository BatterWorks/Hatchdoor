# Hatchdoor

**Self-host your Obsidian vaults: a web UI for you, MCP for your AI agents. No Obsidian, no plugins required.**

Hatchdoor reads your vault directly from disk, and any folder of Markdown notes works. No Local REST API plugin, no desktop app that has to stay running. Browse, search, and edit your notes in a fast web UI, and point a Model Context Protocol (MCP) client like Claude, Claude Code, Codex, Cursor, or Hermes at the same vault so your agent can read, search (keyword and semantic), create, edit, move, and link notes. One server manages as many vaults as you give it, every write goes through the same atomic vault operations the UI uses, with optimistic concurrency and optional automatic git commit-and-push. The web UI and your agents are two front doors to one vault.

Your Markdown files stay the source of truth. Hatchdoor builds a disposable SQLite read model it can rebuild from the vault at any time.

The runtime image is **distroless and rootless**. It is built on `gcr.io/distroless/cc-debian13:nonroot`, ships no shell or package manager, and runs as an unprivileged `nonroot` user.

- **Source and full README:** https://github.com/BatterWorks/Hatchdoor
- **Documentation:** https://docs-hatchdoor.battercloud.cc
- **Live demo:** https://hatchdoor.battercloud.cc

## Tags

- `latest` and `<version>`: the image, for Docker and Podman alike
- `podman-latest` and `podman-<version>`: old names that stopped at 2.11.0 and get no new versions. If your `image:` line still names one, change it to `latest` or `<version>`.
- `nightly` and `nightly-YYYYMMDD-<shortsha>`: development builds, see below

`nightly` is the newest development build that has run healthy on the maintainer's own instance, for amd64 and arm64. Each published build also has a dated tag, which never changes and is kept for 14 days, longer while `nightly` still points to it. A nightly may break, can carry unfinished features, and reports itself as `2.x.y (dev <sha>)` in its startup log. Before switching, stop Hatchdoor and back up `data/state` and, coming from 2.x, `data/cache/settings.json`: an older release may be unable to read what a nightly stored. [Try the nightly build](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/install-hatchdoor-with-docker-compose#optional-try-the-nightly-build) explains the backup, how to go back to a release, and where to report a problem.

## Quick start

[Install Hatchdoor with Docker Compose](https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/install-hatchdoor-with-docker-compose) explains every step below. This is the short version.

Create `compose.yaml` in an empty folder:

```yaml
services:
  hatchdoor:
    image: battermanz/hatchdoor:latest
    container_name: hatchdoor
    env_file:
      - .env
    environment:
      HOST: 0.0.0.0
      PORT: "42824"
      VAULT_PATH: /data/vault
      HATCHDOOR_CACHE_DB: /data/cache/hatchdoor-cache.sqlite3
    ports:
      # Safe default: only the Docker host can connect.
      - "127.0.0.1:42824:42824"
    volumes:
      - ${HOST_VAULT_PATH:-./vault}:/data/vault
      - ${HOST_CACHE_PATH:-./data/cache}:/data/cache
      - ${HOST_STATE_PATH:-./data/state}:/data/state
      - ${HOST_PEOPLE_PATH:-./people}:/data/people
      - ${HOST_MODELS_PATH:-./models}:/models
    restart: unless-stopped
    stop_grace_period: 3m
    healthcheck:
      test: ["CMD", "/app/hatchdoor", "--healthcheck"]
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 40s
```

Next to it, create `.env` with the full path to the folder that holds your notes:

```env
HOST_VAULT_PATH=/absolute/path/to/your/markdown-vault
```

Hatchdoor runs as user `65532`, not as you. Create its data folders and hand them to that user before the first start:

```bash
mkdir -p data/cache data/state models people
chmod 700 data/cache data/state models people
sudo chown -R 65532:65532 data models people
```

`data/state` says who can sign in and holds the agent keys and the list of your Vaults. Back it up and keep it secret. `people` gets one folder per person, with the Vaults they add by name or from a Git address, so back it up like your notes. `models` holds the downloaded search model.

Start it:

```bash
docker compose up -d
```

The first start writes a one-time setup link to a file. Read it with `sudo cat data/state/setup-link.txt`, open it in your browser, choose a sign-in name and a password, and scan the code it shows with an authenticator app on your phone. The link works once, for 24 hours; `docker compose exec hatchdoor /app/hatchdoor --setup-link` prints a fresh one.

Then pick a search model. A fresh install has no Vaults: the setup checklist that opens next walks you through adding your notes folder and connecting your agent. From then on, open `http://localhost:42824` and sign in.

With Podman, use `podman compose` and the same image, and with rootless Podman replace the `sudo chown` line with `podman unshare chown -R 65532:65532 data models people` and `sudo cat` with `podman unshare cat`.

The [GitHub README](https://github.com/BatterWorks/Hatchdoor#readme) covers MCP client setup, configuration and every environment variable.

## License

AGPL-3.0-only
