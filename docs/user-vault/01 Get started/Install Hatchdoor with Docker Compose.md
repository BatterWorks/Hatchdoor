---
tags: [type/tutorial, topic/installation]
---

# Install Hatchdoor with Docker Compose

This page gets Hatchdoor running on your computer. You create two small text files, run one command, open a link that lets you choose a password, and pick a search model. It takes about ten minutes plus the model download. You do not need to download Hatchdoor's source code.

You type the commands below in a terminal. On Linux and macOS that is the Terminal app. On Windows, use PowerShell or the WSL terminal.

## 1. Create the deployment folder

Make a new, empty folder for Hatchdoor, for example `hatchdoor` in your home folder, and open your terminal inside it. Everything Hatchdoor keeps about itself (its settings, its search data, the downloaded model) ends up in this folder, and so do Vaults you start in Hatchdoor. The notes you already have stay wherever they are.

In that folder, create a file named `compose.yaml` with exactly this content:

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
      # Safe default: only the Docker host can connect. See the LAN option below.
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

You don't need to change anything in it. In case you are curious:

- The `ports` line means only this computer can open Hatchdoor. Other devices on your network cannot, until you choose to allow it (see [[#Optional: expose Hatchdoor to your LAN]]).
- `HOST: 0.0.0.0` is needed inside the container for Docker to reach Hatchdoor at all. It does not open Hatchdoor to your network; the `ports` line decides that.
- `stop_grace_period: 3m` gives Hatchdoor time to finish a Git sync before it stops. Without it, Docker stops it after 10 seconds, even mid-sync.

## 2. Tell Hatchdoor where your notes are

In the same folder, create a file named `.env` with one line, the full path to the folder that holds your notes:

```env
HOST_VAULT_PATH=/absolute/path/to/your/markdown-vault
```

For example `/home/alex/Notes` on Linux or `/Users/alex/Documents/Notes` on macOS. Hatchdoor can only see this folder and what is inside it. If you put several Vaults inside one parent folder, point `HOST_VAULT_PATH` at the parent and you can add each of them later.

If you leave the line out, Hatchdoor uses a `vault` folder next to `compose.yaml`, which starts empty. The `.env` file itself has to exist, even with nothing in it.

## 3. Prepare the data folders

Hatchdoor runs as a restricted user with the number `65532`, not as you. Create its data folders and hand them to that user before the first start, or Docker creates them owned by the administrator account and Hatchdoor cannot write to them:

```bash
mkdir -p data/cache data/state models people
chmod 700 data/cache data/state models people
sudo chown -R 65532:65532 data models people
```

`people` is the **people folder**. Each person who uses your Hatchdoor gets a folder of their own in it, and the Vaults they add by name or from a Git address are in there. Those are notes, so [[Understand where your data lives|back it up]] like the rest of your notes.

Hatchdoor also needs to read your notes folder. It needs to write to it only if you want to edit notes in the browser or let an agent change them. On Linux, check that user `65532` can read (and, if you want, write) the folder. Don't change the owner of an existing notes folder without thinking about what else uses it.

## 4. Start Hatchdoor

```bash
docker compose up -d
```

Give it a minute. `docker compose logs` then has a line that says nobody has set up this Hatchdoor yet, and names the file that holds the link to do it.

## Open the setup link

Whoever opens the setup link first becomes the admin of this Hatchdoor, so the link is not in the log. It is in a file on the computer that runs Hatchdoor:

```bash
sudo cat data/state/setup-link.txt
```

The file belongs to Hatchdoor's user `65532`, hence `sudo`. Its last line is the link, which looks like this:

```text
http://localhost:42824/setup#a-long-random-code
```

Open it in your browser. If you open Hatchdoor at another address, such as `http://192.168.1.20:42824`, put that address in place of the part before `/setup`. Then choose:

1. **A sign-in name.** Short, without spaces. Other people on this Hatchdoor will see it.
2. **A password** of at least 8 characters. A few words in a row work well. A password that many people use, such as `password123`, is refused.
3. **A code from your phone.** Open an authenticator app on your phone. Any of them works, such as Aegis, 2FAS or Google Authenticator, and on an iPhone the Passwords app does it too. Scan the square code on the page with it, then type the six digits the app shows. If you are doing this on the phone itself, press **Open my authenticator app** instead, or copy the key and paste it in the app. [[How to troubleshoot common problems#You cannot sign in|If another app opens than yours]], the phone chose it.

If you named a [[How to connect a sign-in service|sign-in service]] in `.env`, the page asks after the name whether you want to sign in with a password or with that service. With the service you choose no password, and you add no code either if you sign in there with a passkey or a second step.

**Finish setup** signs you in, and the link stops working. From then on every browser asks for that sign-in name and password, and then for the six digits your app shows at that moment. Tick **Keep me signed in on this device** to stay signed in for 30 days. Without it you sign in again after closing the browser, or after a day without using Hatchdoor.

> [!warning]
> Keep the password somewhere safe, such as a password manager, and turn on your authenticator app's own backup if it has one. Hatchdoor cannot show you either of them again. If you do lose one, [[How to get back in when you are locked out]] says how to choose a new one.

This password is for your browser. An agent never gets it. Each agent gets an agent key, which you make later in Settings.

## Make a fresh setup link

A setup link works once, for 24 hours. If yours is older, or you lost it, run this in the folder with your `compose.yaml` while Hatchdoor is running:

```bash
docker compose exec hatchdoor /app/hatchdoor --setup-link
```

It prints a new link, good for another 24 hours, and the one before it stops working. The command also keeps the new link in `data/state/setup-link-fresh.txt`. The link in `setup-link.txt` no longer works then. Restarting Hatchdoor also writes a new link to `setup-link.txt`, but only when no link works any more.

Once somebody has finished the setup, no setup link works and the command refuses to print one.

## Choose a search model

Once you are signed in, Hatchdoor asks which search model to download. The model is what lets Hatchdoor find notes by meaning, not only by exact words.

| Choice | What you get |
| --- | --- |
| **Accept terms and set up Gemma** | Recommended. Searches in many languages, and uses less memory: about 0.5 GB while indexing. You accept Google's Gemma terms to use it. |
| **Use Nomic instead** | English only, and uses more memory: about 1.3 GB while indexing. Choose it if you don't want to accept the Gemma terms. |

Hatchdoor downloads the model you chose, which can take a few minutes, and keeps it in the `models` folder so it never downloads it again.

If you already run a model server such as Lemonade Server or Ollama, you can name it in `.env` instead, and Hatchdoor skips this step and the download. Every note and every search is then sent to that server, and Hatchdoor has not tested its search quality: see [[Settings and environment variables reference#External search model (environment-only)]].

A fresh install has no Vaults yet, so there is nothing to index. Once the model is ready, Hatchdoor opens the **Set up Hatchdoor** checklist. Continue with [[Connect your first Vault]].

## Add the people folder to an older install

An install made before version 3.0 has no people folder, and goes on working without one. What it cannot do is give people a place for Vaults of their own: adding one by name is refused, with the line that is missing. To add the folder:

1. Make it next to `compose.yaml` and hand it to Hatchdoor's user:

   ```bash
   mkdir -p people
   chmod 700 people
   sudo chown -R 65532:65532 people
   ```

2. Add this line under `volumes:` in `compose.yaml`:

   ```yaml
         - ${HOST_PEOPLE_PATH:-./people}:/data/people
   ```

3. Run `docker compose up -d`.

Everyone who is on the server already gets their folder in it at that start.

If your `compose.yaml` shares all of `/data` as the notes folder, `/data/people` would be inside your notes, so Hatchdoor does not use it. The message then gives you another place and a second line, for `environment:`, that names it.

## Optional: expose Hatchdoor to your LAN

By default only the computer running Hatchdoor can open it. If an agent or browser on another device in your home network needs to connect, replace only the `ports` section of `compose.yaml`:

```yaml
    ports:
      - "42824:42824"
```

Do not change `HOST: 0.0.0.0`. After saving the file, run `docker compose up -d` and open `http://<address-of-the-hatchdoor-computer>:42824` from the other device.

> [!warning]
> This lets every device on your network reach Hatchdoor, protected by your sign-in and your agent keys. Use it only on a network you trust. To reach it from outside your home as well, put HTTPS in front of it: [[How to put Hatchdoor on the internet]]. Port 42824 itself is not the one to forward in your router. Hatchdoor refuses plain HTTP from the internet, and some container set-ups [[The security model#What Docker and Podman pass on|cannot tell the internet from home]].

## Using Podman instead of Docker

Everything on this page works with Podman, with the same image. Use `podman` and `podman compose` wherever it says `docker` and `docker compose`.

In step 3, rootless Podman needs `podman unshare chown -R 65532:65532 data models people` in place of `sudo chown`. Do the same for a custom `HOST_CACHE_PATH`, `HOST_STATE_PATH`, `HOST_PEOPLE_PATH` or `HOST_MODELS_PATH`. To read the setup link, use `podman unshare cat data/state/setup-link.txt` in place of `sudo cat`.

## Optional: try the nightly build

`battermanz/hatchdoor:nightly` is the newest published build of Hatchdoor's development version, for people who want changes before the next release. It is one image for Docker and Podman, on amd64 and arm64. A build is published only after it has passed the test suite and run healthy on the maintainer's own instance. A night with no new or healthy build publishes nothing, and `nightly` stays where it was.

It may still break, and it can carry unfinished features. A nightly may also store its Vault list or its settings in a way an older release cannot read, so make a backup before you switch.

Nightlies sign people in the way Hatchdoor 3.0 does, with a name, a password and a code from an authenticator app, and the web token of 2.x opens only the setup page: [[How to upgrade Hatchdoor#Open the setup page after the update]]. Your agents keep working with the MCP password of 2.x for 30 days from the first start of the nightly, and each need [[How to upgrade Hatchdoor#Give each agent its own key|an agent key]] by then. Going on to 3.0 itself does not start those days again. If you moved to a nightly before 1 January 2027, that password may already be refused: make the keys right away. Leave the `HATCHDOOR_WEB_BEARER_TOKEN` and `HATCHDOOR_MCP_BEARER_TOKEN` lines in `.env`, because 2.x needs them if you go back.

The commands below use the default folders, and a release of 2.x as the version you leave. A nightly keeps `settings.json` in the state folder, so from one nightly to the next the copy of that folder is enough. If you set `HOST_STATE_PATH` or `HOST_CACHE_PATH`, use those folders in place of `data/state` and `data/cache`, and if you set `HATCHDOOR_SETTINGS_FILE`, use that file in place of `data/cache/settings.json`. With rootless Podman, use `podman unshare cp` and `podman unshare mv` in place of `sudo cp` and `sudo mv`.

1. Stop Hatchdoor with `docker compose stop`.
2. Copy the state folder and `settings.json` to a new folder. Both can hold passwords and tokens, so protect the copy. The search data needs no backup. [[Understand where your data lives]] describes each folder.

   ```bash
   mkdir -m 700 backup-before-nightly
   sudo cp -a data/state backup-before-nightly/state
   sudo cp -a data/cache/settings.json backup-before-nightly/settings.json
   ```

   If you never changed a setting there may be no `settings.json`, and the last command says so. If `backup-before-nightly` already exists, use another name, so that you keep the older backup.

3. In `compose.yaml`, change the image line to `image: battermanz/hatchdoor:nightly`.
4. Run `docker compose pull`, then `docker compose up -d`. Run the same two commands again later to get a newer nightly.

Each published build also has a tag of its own that never changes, `nightly-YYYYMMDD-<shortsha>`: its date and the short form of its commit. The [list of tags](https://hub.docker.com/r/battermanz/hatchdoor/tags) shows them. Docker Hub keeps a dated tag for 14 days, and longer while `nightly` still points to it. If your `compose.yaml` names one that is gone, `docker compose pull` fails: choose another.

### Go back from a nightly

Stop Hatchdoor and change the image line to the dated tag of an earlier nightly, or to `latest` for the newest release. Then run `docker compose pull` and `docker compose up -d`. Your notes stay as they are. For a release of 2.x, first put back what it needs: [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x]].

If the older build cannot read what the nightly stored, put back only the file at fault. Stop Hatchdoor, run the commands for that file, then run `docker compose up -d`. They keep the nightly's file beside it, in case you return to a nightly.

Hatchdoor starts but shows no Vaults, and the log names `vaults.json`:

```bash
sudo mv data/state/vaults.json data/state/vaults.json.nightly
sudo cp -a backup-before-nightly/state/vaults.json data/state/vaults.json
```

Hatchdoor does not start, and the log names `settings.json` or a setting. These commands put back the file of an older nightly, from the copy of the state folder. If the copy has none, run only the first one:

```bash
sudo mv data/state/settings.json data/state/settings.json.nightly
sudo cp -a backup-before-nightly/state/settings.json data/state/settings.json
```

You lose the changes you made since the backup in the Vault list or in Settings, whichever you put back, and make them again. A Vault you added on the nightly leaves the list. If Hatchdoor downloaded it from Git, its notes are still in `people`, or in `data/state/vaults` without a people folder, and adding it again downloads a second copy, so first copy any note that was not yet pushed.

Do not put the whole state folder back. It can hold the clones of Git-backed Vaults, with notes changed since the backup.

### Report a problem with a nightly

A nightly says which build it is in its first log lines, such as `Hatchdoor 2.10.1 (dev 593b532)`; `docker compose logs` shows them. Put that line in your report on the [issue tracker](https://github.com/BatterWorks/Hatchdoor/issues). If you turned the [[Usage report reference|usage report]] on, a nightly reports `channel: dev`.

## Behind a reverse proxy

Hatchdoor refuses plain HTTP from outside your home network, so reaching it from the internet takes HTTPS. A reverse proxy or a tunnel adds that in front of Hatchdoor. A VPN such as Tailscale or WireGuard needs none of this: its addresses count as home.

An instance that anyone can reach is protected by HTTPS, by a code from a phone at every sign-in, by a wait after ten wrong guesses and by a key for each agent. [[How to put Hatchdoor on the internet]] explains these, and has a recipe to copy for Caddy, nginx, Traefik, Nginx Proxy Manager, a Cloudflare Tunnel and Tailscale. This section is for a proxy you already have.

1. Have the proxy serve Hatchdoor at an `https://` address, and pass requests on to port 42824. How it gets there depends on where the proxy runs:
   - **On the same computer, not in a container:** at `127.0.0.1:42824`. The `ports` line stays as this guide has it.
   - **In a container:** at `hatchdoor:42824`, once both containers are on the same Docker network.
   - **On another computer:** at this computer's address. Open the port for it first: [[#Optional: expose Hatchdoor to your LAN]].
2. Have it send `X-Forwarded-For` and `X-Forwarded-Proto`. Caddy and Traefik do so by themselves. So does Nginx Proxy Manager, but it needs [[How to put Hatchdoor on the internet#Nginx Proxy Manager|two settings of its own]]. An upload that takes longer than a minute also needs the `readtimeout` line from [[How to put Hatchdoor on the internet#Traefik|the Traefik recipe]]. Plain nginx needs these lines in the `location` block. The last one lets attachments over 1 MB through:

   ```nginx
   proxy_set_header Host $http_host;
   proxy_set_header X-Forwarded-For $remote_addr;
   proxy_set_header X-Forwarded-Proto $scheme;
   client_max_body_size 50m;
   ```

3. Tell Hatchdoor which address the proxy comes from, in `.env`, and run `docker compose up -d`. For a proxy on another computer that is its address. For one in a container on the same Docker network, give the range of that network, which `docker network inspect <network>` shows under `Subnet`, because a container can get another address after a restart:

   ```text
   HATCHDOOR_TRUSTED_PROXY=172.18.0.0/16
   ```

   For a proxy on the same computer that is not in a container, it is the address of the computer itself on that network, its `Gateway`. Fix that address first, with the `networks` part of [[How to put Hatchdoor on the internet#Give the proxy a fixed address]], and give `172.30.42.1`. Otherwise Docker can choose another one later, and Hatchdoor then takes every visitor for somebody at home. Keep `127.0.0.1:` in front of the port: other programs and some visitors arrive from the same address, and could pretend to be anyone.

   An admin can do the same in **Settings** → **Security** → **How people reach this server**, without a restart. It shows the address your own request came through. Either way, whoever was signed in at your `https://` address signs in there once more, except the admin who names the proxy in Settings.

> [!warning] With a range, let only the proxy reach port 42824
> Hatchdoor believes everything in the range. That includes every other container on the network, so keep only the proxy and Hatchdoor on it. It also includes the gateway, the address at which the computer itself and some visitors from outside [[The security model#What Docker and Podman pass on|arrive]]. If one of them can open port 42824 directly, they can pretend to come from any address, and over HTTPS. The proxy reaches Hatchdoor through the Docker network and does not need the port. So take the `ports` section out of `compose.yaml`, or keep `127.0.0.1:` in front of the port as this guide has it, which leaves it to the computer itself. To keep the port open to your home network, or to share the network with other containers, give the proxy's container a fixed address (`ipv4_address` in its Compose file) and name that one address instead of the range.

Without step 3 the proxy still works, and Hatchdoor cannot tell its visitors apart. They all look like the proxy: they count as home, and share one count of wrong guesses. To see whether it worked, sign in through the proxy and look at **Settings** → **Your sign-in and agent keys** → **Where you are signed in**. It shows your own address, and no longer says "through a proxy".

Once HTTPS works, you can have Hatchdoor refuse plain HTTP at home as well, with **HTTPS only** on that same page or with `HATCHDOOR_HTTPS_ONLY=true`. [[The security model#HTTPS]] says what that does and how to get back in if it shuts you out.

If the proxy also signs people in, as Cloudflare Access or an SSO gateway does, pass Hatchdoor's `X-Hatchdoor-Auth` response header through unchanged. Hatchdoor marks its own refusals with it, so the browser can tell Hatchdoor's own sign-in from a proxy session that has ended, and send you to sign in with the proxy again. See [[How to troubleshoot common problems#Sign-in may be required]].

Agents download and upload files through short-lived links that carry the server's address. For those links Hatchdoor learns the address agents used from the proxy's `Forwarded` header, or its `X-Forwarded-Proto` and `X-Forwarded-Host` headers. Caddy, Traefik and Nginx Proxy Manager send them by default. Plain nginx and openresty need `proxy_set_header X-Forwarded-Proto $scheme;` and `proxy_set_header X-Forwarded-Host $http_host;` (`$http_host` keeps a non-standard port, `$host` drops it) in the `location` block. If your proxy cannot send them, or serves Hatchdoor under a path such as `/notes`, set **Public address** in **Settings** → **Agent access (MCP)** instead.

## If your filesystem cannot swap two files in one step

Read this if your notes folder is one of these:

- A Windows folder used through Docker Desktop, such as `C:/Users/alex/Documents/Notes`. That is the normal setup on Windows, so it applies to every Windows install.
- ZFS older than OpenZFS 2.2 (Ubuntu 22.04's standard kernel ships 2.1.5). Check with `zfs version` if you are unsure.
- btrfs on Linux older than 4.7. Some NAS systems, such as Synology DSM on a Linux 4.4 kernel, fall into this group. Check the kernel version with `uname -r` on the host.
- A FUSE mount.
- A USB stick or SD card formatted as exFAT, or as FAT32 on Linux older than 6.0.

On Linux with ext4, XFS, btrfs on Linux 4.7 or later, or ZFS 2.2 or later, the swap is normally supported.

Hatchdoor normally saves a note by writing the new version beside the old one and swapping the two in a single step. That swap is what lets it notice that you also saved the same note in Obsidian at the same moment, and refuse rather than overwrite your change. Those filesystems cannot do the swap.

Your notes still work there: you can edit, move, rename, archive and delete them. Hatchdoor checks the note and then replaces it, in two steps. Saving over a note that changed since it was read is still refused. What you lose is one narrow case: if another program saves the note in the instant between Hatchdoor's check and its replacement, that change is overwritten instead of reported. If you are the only one editing, or use one app at a time, this costs you nothing.

You do not have to set anything. Hatchdoor tests the filesystem when it opens a Vault, writes one line to its log for each Vault that cannot do the swap, and shows the same warning above the note in the browser. Closing the warning hides it for that Vault in that browser.

A FAT32 disk on Linux 6.0 or later is a case in between. Saves there use the swap and are fully protected. Renaming, moving, archiving and deleting use the two steps, because FAT32 cannot swap a file into its new place cleanly. The log line at startup says so, and the browser shows no warning.

A Windows folder has one more difference. It does not tell Hatchdoor when a note changes from the Windows side, so a note you add or edit in another program shows up within about a minute instead of within seconds. See [[How indexing and search work#What happens when a note changes]].

---

Previous: [[Welcome to Hatchdoor]]
Next: [[Connect your first Vault]]
