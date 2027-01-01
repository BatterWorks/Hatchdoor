---
tags: [type/reference, topic/configuration]
---

# Settings and environment variables reference

Every environment variable and live setting Hatchdoor reads, and what each one does. The difference that matters most is when a value can change. An environment-only variable is set in `.env` and needs a restart. A live setting changes from **Settings** or `PATCH /api/settings` with no restart. An agent with an admin key changes the ordinary ones with [[MCP tools reference#People, groups, keys and settings|`change_settings`]]. [[HTTP API reference]] documents the request format of `/api/settings`. This page explains what each key is for.

## Docker Compose host mounts

Compose reads these on the host, and Hatchdoor never sees them. They decide which host folder is mounted where in `compose.yaml`.

| Variable | Default | Mounted as | Contents |
| --- | --- | --- | --- |
| `HOST_VAULT_PATH` | `./vault` | `/data/vault` | Markdown notes and attachments |
| `HOST_CACHE_PATH` | `./data/cache` | `/data/cache` | SQLite search cache. 2.x kept `settings.json` here too |
| `HOST_STATE_PATH` | `./data/state` | `/data/state` | The Vault registry (`vaults.json`), the live settings (`settings.json`), the Vaults that were removed and can still come back (`removed-vaults.json`), any stored Git credentials in either, each Vault's Git poll schedule (`vault-runtime.json`), which Hatchdoor version ran before this one, which agent last connected, which settings the environment sets, how many wrong guesses there were on each of the last 30 days and, with the usage report on, its install ID and when the last report was sent (`instance.json`) |
| `HOST_PEOPLE_PATH` | `./people` | `/data/people` | The people folder: one home folder per person, with the Vaults they added by name or from a Git address, or that were given to them. These are notes, so back them up. |
| `HOST_MODELS_PATH` | `./models` | `/models` | Downloaded embedding model and the Gemma-terms acceptance record. Hatchdoor always keeps its models here and ignores `HF_HOME`. |

See [[Understand where your data lives]] for what to back up.

## Server and storage (environment-only)

Hatchdoor reads these once, when it starts. The Compose file already sets most of them inside the container, so they matter mainly when you run Hatchdoor without Compose.

| Variable | Default | Purpose |
| --- | --- | --- |
| `VAULT_PATH` | `./vault` | The folder Hatchdoor can see Vaults in: `GET /api/v1/folders` lists its subfolders, so a Vault can be picked from what Hatchdoor can see. Nothing in it becomes a Vault by itself. A fresh install starts with no Vaults, and every Vault is one you added. |
| `HATCHDOOR_CACHE_DB` | `./data/cache/hatchdoor-cache.sqlite3` | Where the disposable SQLite search cache lives. |
| `HOST` | `127.0.0.1` | The interface the process binds to. The standard Compose file fixes this at `0.0.0.0` inside the container so Docker's port publishing can reach it. That does not open Hatchdoor to your network: the `ports` line of the Compose file decides who can connect. |
| `PORT` | `42824` | The port the process listens on. |
| `HATCHDOOR_SETTINGS_FILE` | `settings.json` beside the Vault registry | Relocates the live-settings file. 2.x kept it next to `HATCHDOOR_CACHE_DB`. An update copies it from there once, without the two tokens of 2.x, and leaves the old file for the [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x\|way back]]. A file named here stays where it is, and 2.x and 3.0 share it. |
| `HATCHDOOR_VAULT_REGISTRY_PATH` | `/data/state/vaults.json` | Relocates the Vault registry. `just dev-start` points this at `.dev/state/vaults.json` for local development. The files that say who can sign in, the activity record and the setup link are in the same folder (see [[Understand where your data lives]]). `vault-runtime.json`, which remembers when each Git-backed Vault last checked its remote, is written beside it. Deleting that file costs one extra check per Vault at the next start and nothing else. `instance.json`, beside it too, remembers the version that ran before the current one and the last agent that connected over MCP, with when. Deleting it makes the next start count as an upgrade from 2.7.0, or as a fresh install when there is no Vault list and no stored settings, and Settings says no agent has connected until one calls again. It also keeps the names of the settings the environment sets, with a scrambled form of each value, so that the activity record gets a line when one of them changed since the last start. It holds the number of [[The security model#Wrong guesses|wrong guesses]] of each of the last 30 days. And it remembers that the files saying who can sign in exist. If it is gone together with those files, Hatchdoor takes an install with a Vault list for one that comes from 2.x, whose web token then opens the setup page, and one without a list for a fresh one. Either way it writes a setup link. |
| `HATCHDOOR_PEOPLE_PATH` | `/data/people` | The people folder, which holds one home folder per person. Hatchdoor makes the home folders and never the people folder itself. Without one Hatchdoor runs, and whatever needs a home folder is refused with the line to add to the setup file. It must be apart from `VAULT_PATH` and from the folders that hold the Vault registry, the search cache and the settings file: a value that holds one of them or sits inside one stops the start with a message naming both. When only the default does, as with `VAULT_PATH=/data`, Hatchdoor starts without a people folder. The same goes while a Vault on the list is the people folder, holds it or is a folder directly inside it, and **Add a Vault** then tells an admin which. |
| `TZ` | unset (UTC) | The time zone a saved query's `today()` and `now()` follow, as a zone name such as `Europe/Paris`. Unset, they use UTC, so for a reader east of UTC `today()` names yesterday until UTC's midnight. Put it in `.env`; the Compose file passes `.env` to the container. A name the server does not know falls back to UTC in the Docker image. |

## Web access (environment-only)

The browser needs no setting here: people sign in with a name, a password and a code from their phone, which no variable holds (see [[The security model#Signing in]]). What protects the sign-in is under [[#Live settings|Live settings]] below. `HATCHDOOR_WEB_BEARER_TOKEN`, the shared web token of Hatchdoor 2.x, opens the setup page after an update until somebody finishes the setup. The value of the first start of 3.0 counts, and changing it later changes nothing. A fresh install ignores it.

| Variable | Default | Purpose |
| --- | --- | --- |
| `HATCHDOOR_DEMO_MODE` | `false` | Turns the instance into a public demo: anyone looks around without signing in, and every change is refused. What they see depends on `HATCHDOOR_DEMO_PERSON`. A link to a demo page shared in a chat app shows a preview with the page's title and a short description; set `HATCHDOOR_PUBLIC_URL` for the preview to include a picture. Hatchdoor refuses to start with this on while a Vault syncs both ways with Git, and while `HATCHDOOR_MCP_ENABLED` is on with no demo person. Turning it off again tells every admin from when to when the server was public. [[How to set up a public demo]] has the steps, and [[The security model#A public demo]] says what visitors see. Put HTTPS in front of a demo too. |
| `HATCHDOOR_DEMO_PERSON` | unset | The sign-in name of the person whom a demo's visitors look around as. They see the whole app as that person does, Settings included, without folder paths and network addresses. Wins over the person an admin picked in **Settings** → **Security** → **Public demo**. With neither, visitors get the notes of every Vault that is on and no Settings. A demo refuses to start when nobody has this name. Outside demo mode it opens nothing. |
| `HATCHDOOR_DEMO_UMAMI_SCRIPT` | unset | A demo only: the address of the Umami script that counts the demo's visits, such as `https://umami.example.com/script.js`. Needs `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID` too. Every page of the demo then loads it, returning visitors included. An `http://` or `https://` address with a host name or IPv4 address and no query; anything else counts nothing and logs one warning at startup. Ignored outside demo mode, so a regular install never loads an outside script. No cookie, no consent prompt. |
| `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID` | unset | A demo only: the website ID Umami gave the site, a UUID. Needs `HATCHDOOR_DEMO_UMAMI_SCRIPT` too; one without the other counts nothing and logs one warning at startup. Ignored outside demo mode. |

## External search model (environment-only)

Off by default. With none of these set, Hatchdoor downloads and runs its own search model, as [[How indexing and search work]] describes. Set the first two to use a search model running on another server instead: any server that speaks the OpenAI embeddings call, such as Lemonade Server, Ollama, llama.cpp's server or a paid cloud API. Hatchdoor then skips the first-run model screen, the Gemma terms and the download. None of these can be set from **Settings** or by an agent; **Settings** shows the model and its address, read-only, under **Notes handling**.

> [!warning] Your notes leave Hatchdoor
> Every note and every search query is sent to the address you set, which may be another machine or a paid service. Hatchdoor logs a line saying so at every start. Hatchdoor has not tested the external model's search quality and does not vouch for it; it vouches only for its built-in models.

| Variable | Default | Purpose |
| --- | --- | --- |
| `HATCHDOOR_SEARCH_MODEL_URL` | unset | The server's base address in the OpenAI convention, the part before `/embeddings`: `http://localhost:11434/v1` for Ollama, `http://localhost:13305/v1` for Lemonade Server. Hatchdoor posts to `<address>/embeddings`. It must be `http://` or `https://` and must not carry a user name, a password, a query (`?…`) or a fragment (`#…`). Inside Docker, `localhost` is the Hatchdoor container itself: use the other machine's address, or `host.docker.internal` with `extra_hosts: ["host.docker.internal:host-gateway"]` in `compose.yaml` for a server on the same computer. |
| `HATCHDOOR_SEARCH_MODEL_NAME` | unset | The model name sent with each request, as the server knows it, such as `nomic-embed-text`. Needed with the address: one without the other stops Hatchdoor at startup with a message naming both. |
| `HATCHDOOR_SEARCH_MODEL_API_KEY` | unset | Sent as `Authorization: Bearer <key>`, for a server that asks for one. Never shown in **Settings**, logged or stored with the index. |
| `HATCHDOOR_SEARCH_MODEL_QUERY_PREFIX` | empty | Text put in front of every search query, for a model trained with one, such as `search_query: ` for Nomic Embed Text. Kept exactly as written, trailing space included, so quote it in `.env`. |
| `HATCHDOOR_SEARCH_MODEL_DOCUMENT_PREFIX` | empty | Text put in front of every piece of a note, such as `search_document: ` for Nomic Embed Text. |

A key or a prefix set without the address is ignored, with one warning at startup. Changing the address, the name or either prefix, or going back to a built-in model by removing them, rebuilds every Vault's index at the next start. So does a server that starts answering with vectors of another size: each start asks it for up to 5 seconds. While the server cannot be reached, browsing and exact-word search keep working and search by meaning says it is unavailable; [[How to troubleshoot common problems]] covers that.

## The outside sign-in service

Off by default. An admin connects a service such as Pocket ID, Authelia, Keycloak or authentik in **Settings** → **Security**, or you name it here. [[How to connect a sign-in service]] walks through both. A service named here always wins: **Settings** then shows it, without the secret, and cannot change it. It counts from the next start.

| Variable | Default | Purpose |
| --- | --- | --- |
| `HATCHDOOR_SIGN_IN_SERVICE_URL` | unset | The address of the service, which starts with `https://`. It is the *issuer* of OpenID Connect: Hatchdoor reads the rest from `<address>/.well-known/openid-configuration`. |
| `HATCHDOOR_SIGN_IN_SERVICE_CLIENT_ID` | unset | The client ID the service gave Hatchdoor. |
| `HATCHDOOR_SIGN_IN_SERVICE_CLIENT_SECRET` | unset | The client secret that goes with it. Never shown in **Settings**, logged or written to the state folder. |
| `HATCHDOOR_SIGN_IN_SERVICE_NAME` | the host name in the address | The name on the button, as in "Sign in with Pocket ID". |
| `HATCHDOOR_SIGN_IN_SERVICE_STRONG_WORDS` | empty | Words, separated by commas, that say somebody signed in with a passkey or a second step. They are added to `phr`, `phrh` and `mfa`. See [[How to connect a sign-in service#When Hatchdoor still asks for a code]]. |
| `HATCHDOOR_SIGN_IN_SERVICE_DIRECT` | `false` | `true` skips Hatchdoor's own sign-in page and goes straight to the service. The password box is then at `/sign-in`. See [[How to connect a sign-in service#Go straight to the service]]. |

The first three go together: Hatchdoor does not start with only one or two of them, nor with a name, words or `HATCHDOOR_SIGN_IN_SERVICE_DIRECT` and no service, nor with anything but `true` or `false` for that last one. The log names the variable that is wrong. No agent can change any of these.

A start with other values than the start before writes a line in the [[The security model#What is on disk|activity record]] and marks the Settings button for every admin. Remove the lines to disconnect the service. That, and another address, signs out everyone who came in through it, because another address is another service. The accounts people connected then wait until the old address is back.

## HTTPS certificates

Hatchdoor uses the system's trusted certificate authorities for the external search model, an outside sign-in service, update checks and usage reports. In Docker and Podman the system is the container. Adding a certificate to the host alone won't change what Hatchdoor trusts.

If your model server, sign-in service or HTTPS proxy uses a private certificate authority, put its public CA certificate and the public roots you still need in one PEM file. Leave private keys out. On Linux, add these entries to the Hatchdoor service in your Compose file, keeping any existing mounts and settings.

```yaml
volumes:
  - ./roots.pem:/etc/hatchdoor/roots.pem:ro
environment:
  SSL_CERT_FILE: /etc/hatchdoor/roots.pem
```

Make sure the container user can read the file. Recreate the container to apply the change. The bundle affects all of these connections, including any update checks and usage reports you enable. The server certificate must still match the name in the address.

## Live settings

These live in `settings.json`. Leave them out of `.env` to manage them from **Settings** with no restart. A non-empty `.env` value pins that one setting until you remove it from `.env` and restart. Each entry's **Class** says what a change costs: `instant` applies immediately, `reindex` rebuilds each Vault's search index in the background. A `reindex` save asks you to confirm first, then queues one rebuild per Vault that's turned on: each Vault's `search` status reads `stale` while its own rebuild runs, and searching or browsing it keeps working the whole time, answering from the previous index until the new one is ready. Vaults you've turned off aren't touched.

**Security**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_SECOND_STEP` | `everyone` | instant | Who needs a code from their phone, shown in Settings as **Everyone needs a code from their phone**. `everyone`, or `admins`, where the others choose for themselves and need a password of at least 15 characters without a code. Changing it asks an admin for the code from their phone. See [[The security model#The code from your phone]]. |
| `HATCHDOOR_SIGN_IN_DAYS` | `30` | instant | How many days a sign-in lasts at most, a whole number from 1 to 30, shown in Settings as **How long a sign-in lasts**. Fewer signs out at once every device that signed in longer ago. |
| `HATCHDOOR_TRUSTED_PROXY` | unset | instant | The reverse proxy or tunnel in front of Hatchdoor, as one IP address such as `172.18.0.5` or one range such as `172.18.0.0/16`, shown in Settings as **Trusted proxy**. Only from there does Hatchdoor believe `X-Forwarded-For` and `X-Forwarded-Proto`, which say who the visitor is and whether they used HTTPS. It has to be the address that Hatchdoor sees the proxy at, and a host name does not work. Changing it asks an admin for the code from their phone. See [[The security model#Where a visitor comes from]]. |
| `HATCHDOOR_HTTPS_ONLY` | `false` | instant | **HTTPS only**. On, Hatchdoor refuses plain HTTP from everywhere, home included, for browsers and agents. Only a connection to `localhost` that starts where Hatchdoor itself runs still gets in. Name the trusted proxy too, or nobody else gets in. Off, plain HTTP works from home addresses only, and in a demo from everywhere. Changing it asks an admin for the code from their phone, and Settings turns it on only over HTTPS. See [[The security model#HTTPS]]. |

A value in `.env` that one of these four cannot take stops the start, and the log names the setting. No agent can change them.

**Note handling**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_ARCHIVE_PREFIX` | `90-archive/` | instant | The instance-wide default archive folder `archive_note` moves a note into, when a Vault doesn't override it with its own `archive_folder`. |
| `HATCHDOOR_EMBED_LAYERS` | `true` | reindex | Whether notes on a demoted [[The layer system\|layer]] can be found by meaning. Off, they are still found by exact words, and the index is smaller and faster to build. Changing it rebuilds every Vault that's turned on, one at a time. |

**Layout**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_SIDEBAR_CHANGED_ON_DISK` | `true` | instant | Shown in Settings as **Show Changed on disk**. Off removes the **Changed on disk** list from the sidebar, the phone's drawer and Home, for every admin. Hatchdoor keeps noticing changes, so turning it back on shows them all, folded or unfolded as each browser last left it. |
| `HATCHDOOR_SIDEBAR_RECENTLY_VIEWED` | `true` | instant | Shown in Settings as **Show Recently viewed**. Off removes the **Recently viewed** list from the sidebar, the phone's drawer and Home, for every admin. Each browser keeps its own list underneath, so turning it back on shows it as it was. |
| `HATCHDOOR_NOTE_WIDTH` | `default` | instant | Shown in Settings as **Note width**. How wide a note's text may run in the Reading view and the editor, for every admin: `default` keeps about 80 characters a line, `wide` about 100, and `full` uses the whole pane. Each is an upper limit, so on a screen narrower than it all three look the same. **Source** keeps its own wider column unless this is `full`. Wide tables and code blocks still scroll sideways. The manual in the Help panel always reads at the default width. A browser picks up a change the next time it draws a note, with no reload. |

A public demo (`HATCHDOOR_DEMO_MODE=true`) with nobody picked has no Settings, so it always shows both lists and the default note width, whatever these settings say. Only an admin's browser reads these settings for now, so someone who is not an admin sees the same.

**Agent access (MCP)**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_MCP_ENABLED` | `false` | instant | Turns `/mcp` on or off, shown in Settings as **Let assistants connect (MCP)**. Changing it asks an admin for the code from their phone. Off, no agent key works and the endpoint returns `404`, as if it did not exist. |
| `HATCHDOOR_MCP_WRITE_ENABLED` | `true` | instant | Allows the MCP tools that change notes, shown in Settings as **Let assistants change notes**. On, each agent key's own level decides. Off, every key only reads. Changing it asks an admin for the code from their phone, and changes which tools Hatchdoor lists, and connected agents are told to refresh their tool list without reconnecting. |
| `HATCHDOOR_MCP_RATE_LIMITS_ENABLED` | `true` | instant | Limits on `/mcp`: at most 120 tool calls per minute per agent key, and for all keys together eight tool calls running at once, two of them searches. A request over a limit is answered `429` with `Retry-After`. Each `search_notes` item inside a `batch` counts as one call. Protocol, discovery and list requests never count. On the older `2025-11-25` revision, opening a session is limited too: 60 handshakes a minute and 32 open sessions per agent key. Off removes the limits. |
| `HATCHDOOR_MCP_ALLOWED_ORIGINS` | `http://127.0.0.1,http://localhost` | instant | The origins allowed to call MCP, checked on every request as a defence against DNS-rebinding attacks. It matters to a browser-based MCP client and rarely to a command-line agent. |
| `HATCHDOOR_PUBLIC_URL` | unset | instant | The address people and agents reach this server at, such as `https://notes.example.com`, shown in Settings as **Public address**. Transfer links, which let an agent download or upload a file without its key, are built on it (see [[The security model#Transfer links]]). When set it always wins. Unset, those links use the address the agent reached the server on, as a proxy reports it in `Forwarded` or `X-Forwarded-Proto`/`X-Forwarded-Host`, else the request's own `http://` and `Host`. Set it when a proxy sends none of those headers or serves Hatchdoor under a path. On a public demo (`HATCHDOOR_DEMO_MODE=true`) it is also what makes the link preview picture appear: a shared link gets its picture and its own address only when this is set, because Hatchdoor never takes that address from the request (see [[The security model#A public demo]]). A setup link starts with it, and so does an invite link, which without it starts with the address in the admin's own browser (see [[How to add people and choose admins#Add a person]]). It matters for security too: a change from a page at this address counts as Hatchdoor's own when a proxy rewrites `Host` (see [[The security model#Changes sent from another website]]). It must be an absolute `http://` or `https://` address without a query. A trailing slash is dropped. |

Agents get in with [[The security model#Agent keys|agent keys]], which people make in the web app and no variable holds. `HATCHDOOR_MCP_BEARER_TOKEN`, the shared MCP password of Hatchdoor 2.x, goes on working for 30 days after an update, as [[The security model#The shared token from 2.x|an agent key that can only lose]]. The value of the first start of 3.0 counts, one saved in Settings on 2.x included, and changing it later changes nothing. A fresh install ignores it.

Above these settings, **Agent access (MCP)** names the last agent that used a tool and how long ago, or says "No agent has connected yet". It is not a setting: Hatchdoor records it on its own and keeps only the name the agent gives itself and the time.

**Uploads**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_MAX_ATTACHMENT_BYTES` | `10485760` (10 MiB) | instant | Size limit for an attachment uploaded through the Web UI, an agent's upload link, or `POST /api/v1/vaults/{vault_id}/attachments`. |
| `HATCHDOOR_MCP_MAX_BASE64_BYTES` | `5242880` (5 MiB, decoded) | instant | Size limit for what an agent moves through MCP's own allowance: `import_attachment` on the way in, and every download on the way out, whether `get_attachment` returns the bytes as base64 or as a download link. The two base64 tools stop at about 5.95 MiB (6,242,304 bytes) whatever this says, since one MCP reply cannot carry more; download links follow the setting. |

**Updates**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_UPDATE_CHECK_ENABLED` | `false` | instant | Shown in Settings as **Tell me about new releases**. On, Hatchdoor sends one `GET` a day to `https://api.github.com/repos/BatterWorks/Hatchdoor/releases/latest` with the user-agent `Hatchdoor` and no version, so GitHub sees the server's IP address and nothing else about the instance. A newer release shows a banner with links to its release notes and to [[How to upgrade Hatchdoor]]. A failed request is logged and tried again the next day. Turning it on checks within a minute; turning it off stops the check at once, both without a restart. Never runs in demo mode. Hatchdoor never upgrades itself. |

**Usage report**

| Key | Default | Class | Purpose |
| --- | --- | --- | --- |
| `HATCHDOOR_USAGE_REPORT_ENABLED` | `false` | instant | Shown in Settings as **Send a usage report**. This is telemetry. On, Hatchdoor makes a random install ID and sends one small report a day to `https://telemetry-hatchdoor.battercloud.cc`, saying what the install runs on and which parts of Hatchdoor it uses, and nothing about your notes. Settings shows the exact report, on or off. Turning it off deletes the install ID and everything kept for the report; turning it on again makes a new ID. Both take effect without a restart. Never active in demo mode. [[Usage report reference]] lists every field. |

**Legacy single-Vault keys**

These configured a single-Vault deployment before the Vault registry existed. Releases 2.5.0 to 2.7.x imported them into a Vault once; this version no longer does. Each Vault's own field (`source`, `https_credentials`, `commit_identity`) is the only place the setting lives, and none of these override it. See [[HTTP API reference#Settings|the HTTP API reference's Settings section]].

| Key | Legacy default | Was imported as |
| --- | --- | --- |
| `HATCHDOOR_EXCLUDE` | empty | A Vault's `exclude_patterns` |
| `HATCHDOOR_GIT_SYNC_ENABLED` | `false` | A Vault's Git `mode` |
| `HATCHDOOR_GIT_HTTPS_USERNAME` | `hatchdoor` | A Vault's `https_credentials` username |
| `HATCHDOOR_GIT_HTTPS_TOKEN` | empty | A Vault's `https_credentials` token |
| `HATCHDOOR_GIT_REMOTE` | `origin` | Which remote in the legacy repository to read: its URL became the imported Vault's `source` repository URL |
| `HATCHDOOR_GIT_BRANCH` | `main` | A Vault's `branch` |
| `HATCHDOOR_GIT_AUTHOR_NAME` / `HATCHDOOR_GIT_AUTHOR_EMAIL` | `Hatchdoor` / `hatchdoor@localhost` | A Vault's `commit_identity`, see the note below |
| `HATCHDOOR_GIT_DEBOUNCE_SECONDS` | `30` | Nothing. Retired once imported |

`HATCHDOOR_GIT_AUTHOR_NAME` and `HATCHDOOR_GIT_AUTHOR_EMAIL` are the one pair still in use. Hatchdoor signs commits with them in any Vault that has no `commit_identity` of its own. Changing either in **Settings** applies to the next commit Hatchdoor makes in such a Vault, with no restart. A Vault that has its own `commit_identity` ignores them.

> [!warning]
> Remove these from `.env`, except the two author keys. Hatchdoor logs a warning at startup naming any of the others that are still set, because they do nothing there. Saving any of them except the two author keys through the settings API is refused, and every start removes them from the settings file, logging a warning that names each one it found. An install from 2.4.x or earlier that still stores the retired Git settings (every key above except `HATCHDOOR_EXCLUDE` and the two author keys) in its settings file, with no Vault registry, refuses to start: upgrade it to a 2.5.0 to 2.7.x release first, which imports them, then to this version. See the [legacy single-Vault upgrade guide](https://github.com/BatterWorks/Hatchdoor/blob/main/docs/migrations/legacy-single-vault.md) in the repository.

## Logging (environment-only)

| Variable | Default | Purpose |
| --- | --- | --- |
| `RUST_LOG` | `hatchdoor=info,tower_http=info,axum::rejection=warn` | How much each part of Hatchdoor logs, in the standard `tracing` `EnvFilter` syntax. The MCP library (`rmcp`) never logs below info, whatever this says, because its detailed lines carry tool results and the transfer links in them. |

---

Related: [[HTTP API reference]] · [[Install Hatchdoor with Docker Compose]] · [[How to troubleshoot common problems]]
