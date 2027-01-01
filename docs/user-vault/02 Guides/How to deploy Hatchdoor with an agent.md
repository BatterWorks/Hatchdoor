---
tags: [type/how-to, topic/deployment, topic/mcp]
---

# How to deploy Hatchdoor with an agent

This page is written for an AI agent that can run commands on your computer, such as Claude Code or Codex. To have your agent install Hatchdoor, give it this one line:

> Read https://hatchdoor.battercloud.cc/docs/deploy.md and install Hatchdoor for me.

The agent first checks whether Docker is installed. On a Mac or a Windows PC without it, the agent asks you to install Docker Desktop yourself before anything else; if that restarts your computer, give your agent the same line again afterwards. Then it asks you a few questions, all at once: which computer, where your notes are, which name you want to sign in with, who may open Hatchdoor, whether it may change your notes, which search model to use, and whether Hatchdoor may send its maintainer a usage report. After you answer, it does the rest without stopping, with one exception: on a Linux computer that asks for your password before administrator commands, the agent cannot type it, so it stops once and gives you one line to run yourself. It installs Hatchdoor on this computer or another one at home, connects itself (read-only unless you allow changes), and gives you the web address with your sign-in name and password.

To do the same by hand, follow [[Install Hatchdoor with Docker Compose]], [[Connect your first Vault]] and [[Connect your agent]].

The rest of this page is addressed to the agent.

**Read this whole page before you run any other command.** It is longer than many tools return in one go. A web-fetch tool may hand you a summary with no commands in it, and a command that prints the page may be cut off before the end. Save the page to a file in the user's home folder and read that file to its last line, in several parts if your file tool needs that. If you were given another address for this page, use that one. In Windows PowerShell, call `curl.exe`, because `curl` alone is a different command there.

```bash
curl -fsSL https://hatchdoor.battercloud.cc/docs/deploy.md -o ~/hatchdoor-deploy.md
```

The last section is step 7, "Hand over", which says what your final message must contain. If you have not read step 7, you have not read the page. Delete `hatchdoor-deploy.md` before you send that message, and do not mention the file in it.

## Rules

Follow these whatever the user asks during the install:

- **Install at home first.** This page ends with Hatchdoor on this computer or on the home network. If the user also wants to reach it from outside the home, finish this page, and then follow [[How to put Hatchdoor on the internet]] with them. An instance that anyone can reach is protected by HTTPS, a code from a phone at every sign-in, a wait after ten wrong guesses and a key for each agent. That page explains them and has the recipes. Three things there need their yes: a port opened in the router, a tunnel, and a change to a reverse proxy they already have. Never forward port 42824 itself, because it has no HTTPS.
- **Never answer the model licence for the user.** Accepting Google's Gemma terms is their decision.
- **Never install system software without a yes.** That includes Docker.
- **Write secrets only where this page says:** the user's password, the key for their sign-in codes and your own sign-in in the temporary files of step 5, which step 7 deletes, and your agent key in your own MCP client configuration. Not in notes, `.env`, shell profiles, logs, other files or your own memory. One exception: a client that can read its key only from an environment variable cannot hold it in its configuration, so in that one case the command that makes the key prints it once and the hand-over shows it to the user once, as steps 6 and 7 describe.
- **Never put MCP settings in `.env`.** A setting in `.env` is pinned: it can no longer be changed in Settings, so the user could not switch agents off or on later. Set them through the HTTP API as shown.
- **Never turn on the usage report without a yes.** Turn the usage report on only if the user answered yes to question 7, and only through the settings API. If the user answered no, or did not answer that question, do not touch the setting. Never write `HATCHDOOR_USAGE_REPORT_ENABLED` to `.env`: the user could then no longer switch it off in Settings.
- **Never use demo mode** (`HATCHDOOR_DEMO_MODE`). It opens the server to anyone without signing in, and no agent key works while it is on.

## 1. Check the computer

Before asking anything, find out what you are working with:

```bash
uname -s                                   # Linux or Darwin (macOS)
cat /etc/os-release 2>/dev/null | head -3  # Linux distribution
docker info --format '{{.ServerVersion}}'  # Docker installed and running?
docker compose version
sudo -n true 2>/dev/null && echo "sudo: no password" || echo "sudo: asks for a password"  # Linux only, and not as root
```

On Windows, the commands on this page are written for Bash and run as written in Git Bash, which has `curl`, `openssl` and `sed`. Use it if your tool gives you a Bash shell. In PowerShell, translate each command, and keep your variable names distinct: PowerShell treats `$HD` and `$hd` as the same variable. Windows needs none of the `sudo`, `chown` and `setfacl` lines: leave them out.

- `docker info` prints a version: Docker is ready.
- `docker info` fails with a permission error on Linux: Docker is installed. Run every `docker` command on this page with `sudo`.
- `docker info` says it cannot connect, but the `docker` command exists: Docker is installed and stopped. On Linux, start it with `sudo systemctl start docker`, or put that line in the script when `sudo` asks for a password. On macOS or Windows, ask the user to open Docker Desktop, as part of the questions below.
- `docker` is not found, or `docker compose version` fails: Docker or its Compose plugin is missing. On Linux, ask question 6 below. On macOS or Windows, the user installs Docker Desktop first. Send one message about that and nothing else, then wait. Leave the questions of step 2 out of it, even to save time: installing Docker Desktop can restart the computer and end this conversation, and answers given now would be lost. Say first that Docker Desktop is needed only if Hatchdoor should run on this computer: if they want it on another computer at home that you reach over SSH, they tell you so now, skip the install, and you go on to the questions. Give them https://www.docker.com/products/docker-desktop/ and tell them to download it, install it, open it and accept its terms. Say what to expect on Windows: the installer may ask for a restart, and Docker Desktop may then report that WSL is not installed and show a command to run, followed by a second restart. Ask them to come back when Docker Desktop shows that the engine is running, and to start you again with the same one line if this conversation is gone by then. Then run `docker info` again and go on to the questions.

On Linux, the last line says whether `sudo` asks for a password. If it does, you cannot run `sudo` yourself: every `sudo` command on this page then goes the way [[#When sudo asks for a password]] describes. If you are root (`id -u` prints `0`), skip the check and leave `sudo` off every command.

If the user picks another computer in question 1, run the same checks there over SSH once they have answered. You cannot check that computer before asking, so when it runs Linux, question 6 is always part of the interview: its yes or no covers Docker being missing there too.

## 2. Ask everything at once

Ask all of these in one message, so the user can answer in one go. Show the default where a question has one; questions 5 and 6 have none. Explain each one in a sentence; the user may never have used Hatchdoor or Docker.

1. **Which computer should Hatchdoor run on?** This one (the default), or another computer on the home network that you can reach over SSH. For another one, ask for its SSH address, such as `alex@homeserver`.
2. **Where are your notes?** Start empty (the default), an existing folder of Markdown notes on that computer (ask for its full path), or a Git repository (ask for its HTTPS address, and for a private one an access token that can read it). Say with that choice that notes from a Git repository start read-only in Hatchdoor, for the browser and for you alike, and that this can be changed afterwards in the Vault's settings.
3. **Who should be able to open Hatchdoor?** Only the computer it runs on (the default), or every device on the home network. If the answer to question 1 is another computer, do not ask: it has to be the home network, or neither the user's browser nor you could reach it from here. Say so in the questions message.
4. **May I change your notes, or only read them?** Read only is the default. This can be changed later in Settings at any time. Notes from a Git repository start read-only whatever the answer; a yes takes effect once the user has switched that Vault to Two-way.
5. **Which search model?** There is no default; the user must choose:
   - **Gemma**: searches in many languages and uses less memory, about 0.5 GB while indexing. Using it means accepting Google's Gemma terms, at https://ai.google.dev/gemma/terms.
   - **Nomic**: English only, uses about 1.3 GB while indexing, no terms to accept.
6. **Only when Docker or its Compose plugin is missing on Linux, or the user may pick another Linux computer:** may I install Docker if it is missing, following Docker's official instructions for your distribution? Installing it needs administrator rights on that computer. There is no default; the user must choose.
7. **May Hatchdoor send a usage report?** The default is no. Ask this one in exactly these words, changing nothing and adding no opinion of your own:

   > Hatchdoor can send its maintainer one small report a day about how this install is set up: its version, the system it runs on and which features are switched on. Nothing about your notes is sent. The maintainer uses it to decide which platforms to test and which parts of Hatchdoor people rely on. This is telemetry, and it stays off unless you say yes. The full list of what is sent: https://docs-hatchdoor.battercloud.cc/v/bef3df28-8c2e-4722-89ad-bd4d0bcb3def/n/usage-report-reference. May I turn it on? The default is no.

   Only a yes to this question counts as a yes.

8. **Which sign-in name do you want?** It is the name they type in the browser, and other people they add later will see it. The default is their first name, or the name of their user on this computer. No spaces. Tell them you will make a password for it and show it at the end, and do not ask them to type one here. Tell them too that every sign-in asks for a six-digit code from an authenticator app on their phone, such as Aegis, 2FAS, Google Authenticator or the iPhone's Passwords app: they need one of those by the end, and you will give them the key to put in it.

On Linux, if `sudo` asks for a password on this computer, add one sentence to the questions message: you cannot type their password, so part-way through you will give them one line to run in a terminal of their own.

After the user answers, do not stop to ask anything else until the hand-over in step 7, unless something fails that you cannot fix. The one planned stop is that line, on a Linux computer whose `sudo` asks for a password.

## When `sudo` asks for a password

This section is about the computer Hatchdoor will run on. It applies when that computer runs Linux and `sudo -n true` failed there. For another computer you learn that only after the answers, so the message below is the first the user hears of it: explain it there.

You cannot type the user's password, so you cannot run any `sudo` command yourself. Never ask for the password, and never change how `sudo` works. Put every command of steps 1, 3 and 4 that needs `sudo` into one script, and have the user run it once:

1. Do the parts of step 4 that need no `sudo` first: the deployment folder, `compose.yaml` and `.env`.
2. Write the script into the deployment folder as `admin-steps.sh`. The user runs it as the administrator, so leave `sudo` off its lines, and write every path in full: the script does not run in your shell or your folder. Start it with `set -e`. Then, in this order:
   - Docker's installation commands and `systemctl enable --now docker`, only if Docker is missing and the answer to question 6 was yes.
   - `systemctl start docker`, only if Docker was installed and stopped.
   - The `chown` line from step 4.
   - The `setfacl` line from step 4, only for an existing notes folder and only if `setfacl` is installed.
   - `docker compose up -d`, after a `cd` into the deployment folder.
   - A copy of the setup link the user, and so you, can read, because Hatchdoor keeps the link in a file only its own user can open. Hatchdoor can make one a moment after its first start, so wait for that. Once Hatchdoor is set up there is no link, and the script goes on without one:

     ```bash
     for i in $(seq 1 60); do [ -s /home/alex/hatchdoor/data/state/people.json ] && break; sleep 1; done
     rm -f /home/alex/.hatchdoor-setup-link
     (umask 077; docker exec hatchdoor /app/hatchdoor --setup-link > /home/alex/.hatchdoor-setup-link) || true
     chown "$SUDO_USER" /home/alex/.hatchdoor-setup-link
     ```
   - A last line that prints that it finished.

   Running it a second time must do no harm.
3. Tell the user in one message what the script does, and that it asks for their password because you cannot type it. Ask them to open a new terminal window, run this line, and tell you when it says it finished. It has to be a terminal of their own: a command run through you, such as one typed after Claude Code's `!`, gives `sudo` nowhere to ask for the password.

   ```bash
   sudo bash ~/hatchdoor/admin-steps.sh
   ```

   For another computer, the line is `ssh -t alex@homeserver 'sudo bash ~/hatchdoor/admin-steps.sh'`.
4. When they say it finished, carry on with step 5. If it failed, ask for the last lines it printed, fix the script and ask them to run it again. If `sudo` refuses them altogether, they are not an administrator on that computer, and someone who is has to run the line.

The script holds no secret and may stay in the folder. If a later `docker` command needs `sudo`, for example to read the logs after a failure, ask the user to run it the same way.

## 3. Install Docker, if needed

Only with a yes to question 6. Follow the page for the user's distribution at https://docs.docker.com/engine/install/, using Docker's own package repository; it installs the Compose plugin too. Then start Docker and make it start at boot:

```bash
sudo systemctl enable --now docker
```

Install only what Docker's page lists. The yes to question 6 covers Docker and nothing else, `setfacl` included: step 4 says what to do without it.

Do not add the user to the `docker` group; that is a change they did not ask for. Use `sudo docker` instead.

## 4. Install Hatchdoor

For another computer, run the commands in this step there, over SSH. API calls in step 5 run from wherever you are.

Your tool may run each command in a new shell, where the variables and functions an earlier command set are gone. Keep the lines that set one in the same command as the lines that use it: `NOTES` in this step, `six_digits`, `REV` and `AGENT_KEY` in step 5, `SID` and `mcp` in step 6. `HD` and `JAR` are used all through steps 5 and 6, so set them again at the start of each command with the lines step 5 opens with. Apart from the two files those lines name, never write a password or a key to a temporary file to carry it from one command to the next.

Create the deployment folder:

```bash
mkdir -p ~/hatchdoor && cd ~/hatchdoor
mkdir -p data/cache data/state models people vault
chmod 700 data/cache data/state models people
```

Create `compose.yaml` in it with exactly this content:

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

If the answer to question 3 is the home network, change the `ports` line to `- "42824:42824"`. Leave `HOST: 0.0.0.0` as it is either way: it is the listener inside the container, and only the `ports` line decides who can connect.

Write `.env`. It has to exist, even when nothing goes in it:

```bash
umask 077
touch .env
```

If the notes are an existing folder, set `NOTES` to its full path (the example is a placeholder) and add it:

```bash
NOTES='/home/alex/Notes'
printf 'HOST_VAULT_PATH=%s\n' "$NOTES" >> .env
```

On Windows, write the folder with forward slashes, such as `C:/Users/alex/Documents/Notes`.

Hatchdoor runs as user `65532`, not as the user. On Linux, give that user its folders:

```bash
sudo chown -R 65532:65532 data models people vault
```

On Linux with an existing notes folder, also let user `65532` read and write it, without changing its owner:

```bash
sudo setfacl -R -m u:65532:rwX -m d:u:65532:rwX "$NOTES"
```

A note Hatchdoor edits then belongs to user `65532`, because only root may hand a file to another user. Its former owner keeps the access they had through an entry Hatchdoor adds to the note's access list, so they can still open and save it.

Many Linux systems do not have `setfacl` installed. If it is missing, leave the folder's permissions alone; do not install it or change the folder's owner. Hatchdoor can usually still read the notes, so search works, but neither the browser nor an agent can change them. Step 5 shows whether that happened, and step 7 says how to tell the user. macOS and Windows need neither command; Docker Desktop handles access.

Start Hatchdoor:

```bash
docker compose up -d
```

## Finding the home-network address

Steps 5 and 7 need the address other devices at home use to reach the computer Hatchdoor runs on. A computer often has several addresses: Docker's own networks, a VPN, a second network card. Use the one its default route goes through. Each command below prints that one IPv4 address and sends nothing over the network. For another computer, run it there over SSH.

```bash
# Linux:
ip -4 route get 1.1.1.1 | sed -n 's/.* src \([0-9.]*\).*/\1/p'
# macOS:
ipconfig getifaddr "$(route -n get default | awk '/interface:/ {print $2}')"
# Windows, in Git Bash:
powershell.exe -NoProfile -Command "(Find-NetRoute -RemoteIPAddress 1.1.1.1 | Select-Object -First 1).IPAddress"
```

In PowerShell, run the part between the double quotes of the Windows line.

Use that address wherever this page says home-network address. Two cases need more care, and neither is a reason to stop and ask:

- **The command prints nothing.** The computer has no default route. List its IPv4 addresses (`ip -4 addr` on Linux, `ifconfig` on macOS, `ipconfig` on Windows).
- **The default route belongs to a VPN.** There are two signs. The address starts with `100.`. Or the route goes through a VPN's interface: `ip -4 route get 1.1.1.1` names it on Linux, such as `tun0`, `wg0` or `tailscale0`; `route -n get default` names it on macOS, a `utun` interface; `Find-NetRoute -RemoteIPAddress 1.1.1.1` names it on Windows, as the `InterfaceAlias` of a VPN adapter. List the IPv4 addresses the same way.

In both cases, first leave out `127.0.0.1` and every address that belongs to Docker or a VPN: on Linux the `docker0` and `br-` interfaces, on macOS and Windows any adapter named for Docker, WSL or a VPN. Of what is left, use the address on a wired or Wi-Fi interface that starts with `192.168.`, `10.` or `172.16.` to `172.31.`. In the hand-over, name every address you could have used and say which one you used, so the user can try another if the first does not open.

## 5. Set it up through the API

Point `HD` at Hatchdoor and name the three temporary files, all on the computer you run commands on:

```bash
HD=http://127.0.0.1:42824
PASSWORD_FILE=~/.hatchdoor-first-password
KEY_FILE=~/.hatchdoor-first-key
JAR=~/.hatchdoor-agent-sign-in
```

For another computer, use its home-network address (see [[#Finding the home-network address]]), for example `HD=http://192.168.1.20:42824`. If your variables do not last between commands, start each command of this step with these four lines.

Wait until Hatchdoor answers:

```bash
until curl -sf "$HD/health" >/dev/null; do sleep 2; done
```

**Finish the setup.** A fresh Hatchdoor belongs to whoever opens its one-time setup link first. Every sign-in also needs a six-digit code, which an authenticator app works out from a key and the time. Have Hatchdoor print a link, make a password and a key, and set it up with the sign-in name from question 8, all without printing any of them. `six_digits` works out the code the app will show, so that you can finish the setup before the user has added the key to their phone. `SIGN_IN_NAME` below is a placeholder:

```bash
SIGN_IN_NAME='alex'
umask 077
[ -s "$PASSWORD_FILE" ] || openssl rand -hex 12 > "$PASSWORD_FILE"
[ -s "$KEY_FILE" ] || openssl rand -base64 200 | LC_ALL=C tr -dc 'A-Z2-7' | cut -c 1-32 > "$KEY_FILE"
six_digits() {
  key=$(awk -v abc=ABCDEFGHIJKLMNOPQRSTUVWXYZ234567 '{ for (i = 1; i < 32; i += 4) {
    v = 0; for (j = 0; j < 4; j++) v = v * 32 + index(abc, substr($0, i + j, 1)) - 1
    printf "%05x", v } }' "$KEY_FILE")
  mac=$(printf %b "$(printf '%016x' $(($(date +%s) / 30)) | sed 's/../\\x&/g')" |
    openssl dgst -sha1 -mac HMAC -macopt "hexkey:$key" | sed 's/.* //')
  at=$((0x$(printf %s "$mac" | cut -c 40) * 2 + 1))
  printf '%06d' $(((0x$(printf %s "$mac" | cut -c "$at-$((at + 7))") & 0x7fffffff) % 1000000))
}
LINK=$(MSYS_NO_PATHCONV=1 docker exec hatchdoor /app/hatchdoor --setup-link) &&
curl -sS --fail-with-body -c "$JAR" -X POST "$HD/api/v1/setup" \
  -H "Content-Type: application/json" \
  -d '{"code": "'"${LINK##*\#}"'", "sign_in_name": "'"$SIGN_IN_NAME"'", "password": "'"$(cat "$PASSWORD_FILE")"'",
       "authenticator_key": "'"$(cat "$KEY_FILE")"'", "authenticator_code": "'"$(six_digits)"'"}'
```

`MSYS_NO_PATHCONV=1` keeps Git Bash on Windows from rewriting the path, and does nothing elsewhere.

For another computer, run the `docker exec` part there: `LINK=$(ssh alex@homeserver "docker exec hatchdoor /app/hatchdoor --setup-link") &&`.

If you cannot run `docker` yourself, because `sudo` asks for a password, take the link from the copy `admin-steps.sh` made instead: `LINK=$(tail -n 1 ~/.hatchdoor-setup-link) &&`, or `LINK=$(ssh alex@homeserver 'tail -n 1 ~/.hatchdoor-setup-link') &&` when Hatchdoor is on another computer. Delete that copy once the setup is done.

The answer is `{"state":"signed_in", ...}`, and `$JAR` now holds your sign-in, which every command below sends with `-b "$JAR"`. It ends after a day without use. Anything else:

- **An error with a `field`.** That value has to change: a sign-in name takes no spaces and none of `"`, `,` and `:`. Run the block again after the change.
- **`wrong_authenticator_code`.** Each code works once and lasts about 30 seconds, so wait 30 seconds and run the block again. If it is refused again, the clock of this computer or of the one running Hatchdoor is wrong: `date -u` on both shows which. Have the user set it right.
- **An error from `docker` or `ssh`.** No link was made and nothing was sent. Fix what it says, such as a missing `sudo`, and run the block again.
- **"This Hatchdoor is already set up", or `setup_link_dead`.** Either your own setup went through and its answer got lost, or this Hatchdoor is somebody else's. Sign in with the password and the key you made to find out. This needs `six_digits` from the block above:

  ```bash
  curl -sS --fail-with-body -c "$JAR" -X POST "$HD/api/v1/sign-in" \
    -H "Content-Type: application/json" \
    -d '{"sign_in_name": "'"$SIGN_IN_NAME"'", "password": "'"$(cat "$PASSWORD_FILE")"'",
         "authenticator_code": "'"$(six_digits)"'"}'
  ```

  `{"state":"signed_in", ...}` means it was yours: go on. If it is refused, stop and ask the user, because this Hatchdoor is already somebody's. The one exception is a copy from `admin-steps.sh` that is more than 24 hours old: `curl -s "$HD/api/v1/session"` then says `not_set_up`, and the user runs the script again.

**Apply the model choice** from question 5. Hatchdoor starts downloading the model in the background.

```bash
# Gemma:
curl -sf -X POST "$HD/api/model/accept-gemma" -b "$JAR"
# or Nomic:
curl -sf -X POST "$HD/api/model/decline-gemma" -b "$JAR"
```

**Let agents connect, and make your own key.** An agent gets in with an agent key, which belongs to one person. Yours belongs to the user. Never use the user's password for it. Both steps ask for a fresh six-digit code: each code works once, and the setup used one, so the block waits 30 seconds first. It needs `six_digits` from the setup block above, in the same command.

Set `KEY_LEVEL` to `read_write` only if the answer to question 4 was yes, and to `read` otherwise. Do the same for a Git repository, although that Vault starts read-only: the key then already matches the user's answer on the day they switch the Vault to Two-way. `KEY_NAME` is what the user sees in their list of keys, so name yourself and the computer you run on. If your client can read its key only from an environment variable, skip this block for now: step 6 says when to run it.

```bash
KEY_NAME='Claude Code on this computer'
KEY_LEVEL=read
sleep 30
curl -sS --fail-with-body -X PATCH "$HD/api/settings" \
  -b "$JAR" \
  -H "Content-Type: application/json" \
  -d '{"updates": {"HATCHDOOR_MCP_ENABLED": "true"}, "proof": "'"$(six_digits)"'"}' >/dev/null &&
AGENT_KEY=$(curl -sf -X POST "$HD/api/v1/me/agent-keys" \
  -b "$JAR" \
  -H "Content-Type: application/json" \
  -d '{"name": "'"$KEY_NAME"'", "level": "'"$KEY_LEVEL"'", "vaults": "every", "ends_at": null}' |
  sed -n 's/.*"key":"\([^"]*\)".*/\1/p') &&
[ -n "$AGENT_KEY" ] && echo "The key is made."
```

If it does not end with `The key is made.`, the answer above says why. On `wrong_proof`, wait 30 seconds and run the block again.

The key exists only in the `AGENT_KEY` variable until your client configuration holds it, and Hatchdoor cannot show it again. If your variables do not last between commands, save it there in this same command, right after it was made: for Claude Code, that is the `claude mcp add` line from step 6. When you need the key again, read it from that configuration into a variable. Do not use a command that prints it, such as `claude mcp get`. The one command that may print it is the last one of step 6, for a client that reads its key only from an environment variable.

**Turn on the usage report, only on a yes.** Run this only if the user answered yes to question 7. On a no, or when that question went unanswered, skip it and send nothing: the setting is off already. This is the only way you may turn the report on. Do not add the variable to `.env`.

```bash
curl -sf -X PATCH "$HD/api/settings" \
  -b "$JAR" \
  -H "Content-Type: application/json" \
  -d '{"updates": {"HATCHDOOR_USAGE_REPORT_ENABLED": "true"}}'
```

**Create the Vault.** A fresh install has none, and Hatchdoor never creates one by itself. Every change to the Vault list must name the list's current `registry_revision`, so read it first:

```bash
REV=$(curl -sf "$HD/api/v1/vaults" -b "$JAR" \
  | sed -n 's/.*"registry_revision":\([0-9]*\).*/\1/p')
```

For an empty start or an existing folder, the Vault is the whole mounted folder:

```bash
curl -sf -X POST "$HD/api/v1/vaults" \
  -b "$JAR" \
  -H "Content-Type: application/json" \
  -d '{"expected_registry_revision": '"$REV"', "name": "Notes",
       "source": {"type": "local", "path": "/data/vault"}}'
```

For a Git repository, Hatchdoor downloads it into the user's own folder, `people/<sign-in name>/Notes`, and pulls changes every 15 minutes. Add `https_credentials` only for a private repository:

```bash
curl -sf -X POST "$HD/api/v1/vaults" \
  -b "$JAR" \
  -H "Content-Type: application/json" \
  -d '{"expected_registry_revision": '"$REV"', "name": "Notes",
       "source": {"type": "managed_git",
                  "repository_url": "https://github.com/alex/notes.git",
                  "mode": "pull_only", "poll_interval_secs": 900},
       "https_credentials": {"token": "<access token>"}}'
```

`pull_only` means Hatchdoor only reads from the repository and never pushes, and it refuses every change to the notes, from the browser and from an agent alike. Always create a Git Vault this way, whatever the answer to question 4 was: changing notes needs the Two-way mode and an access token that can push, and setting those up is the user's decision to make later. [[How to set up a Git-backed Vault]] explains the modes, which the user can switch between in the Vault's settings. Until its first clone finishes, a Git Vault reports that its repository is unavailable; that is expected.

**Wait until everything is ready.** `/ready` answers `200` once the model has downloaded and the Vault has finished its first index. Depending on the connection and the number of notes, that takes from under a minute to much longer:

```bash
until curl -sf "$HD/ready" >/dev/null; do sleep 5; done
```

On Windows, expect the long end of that. After the model's download has finished, loading it took about 17 minutes on a slow test computer. All that time `/ready` answers `503` and the Vault shows `"search": "unavailable"`. `docker logs hatchdoor` says `Search model is still loading` every 30 seconds, with the time it has taken so far. That is slow, not stuck. Keep waiting: if your tool ends a command that runs too long, run the same wait again. Do not restart the container, because that starts the loading over. While the model downloads, the log says `Search model is still downloading` every 30 seconds instead, and `GET $HD/api/startup-status` shows `"step": "download"` with the bytes so far; once it is loading, `"step": "load"`. A download that receives no data for 60 seconds is stopped. Stop waiting only when the Vault list, read with the next command, shows an error, or the log has a line that starts `Model download/load failed`. That line means the download broke or stalled and Hatchdoor has given up on it. Start it again without restarting the container; it continues from the files already fetched. Then go back to waiting:

```bash
curl -sf -X POST "$HD/api/model/retry" -b "$JAR"
```

The log on Windows also warns that compare-and-swap is unavailable on the Vault's filesystem. Every Windows folder used through Docker Desktop gets that warning. It needs no action and no line in the hand-over. [[Install Hatchdoor with Docker Compose#If your filesystem cannot swap two files in one step]] explains it.

Then read the Vault list once more:

```bash
curl -sf "$HD/api/v1/vaults" -b "$JAR"
```

The Vault should show `"search": "ready"`. `"local_content": "read_write"` means Hatchdoor can write to the notes folder. `"read_only"` means it can read the folder but not write to it, so neither the browser nor an agent can change notes, whatever the answer to question 4 was (see the `setfacl` note above). Step 7 has the lines to give the user in that case. A Git Vault is the exception to reading this field: it shows `"local_content": "read_write"` and still refuses every change, because it is `pull_only`. Go by the fact that you created the Vault from a Git repository, and use the Git lines in step 7. A Vault that failed shows the reason in `activation_error`, `search_error` or `git_error`. Fix what you can, and say what you could not in the hand-over. [[Vault lifecycle states]] explains each state.

## 6. Connect yourself and prove it works

Add Hatchdoor to your own MCP client configuration as a Streamable HTTP server at `$HD/mcp`, with the header `Authorization: Bearer <agent key>`. Write the key into the client's own configuration, nowhere else. Claude Code, for example:

```bash
claude mcp add --transport http --scope user hatchdoor "$HD/mcp" \
  --header "Authorization: Bearer $AGENT_KEY"
```

[[Connect your agent#Configure your MCP client]] lists the configuration for Codex, OpenClaw and Hermes. Where it uses an environment variable, put the key straight into the configuration file instead. If your client can read its key only from an environment variable, follow [[#A client that reads its key only from an environment variable]] below instead of the rest of this step.

Then prove it works. If your client loads new servers straight away, call the tools from it. Otherwise call them over HTTP, as below. Put your own client in `clientInfo`. `name` is the name your client itself sends when it connects: `claude-code` for Claude Code, `codex-mcp-client` for Codex, `cursor-vscode` for Cursor, `openclaw` for OpenClaw, `hermes` for Hermes. Hatchdoor tells agents apart by it, so if you are none of these and do not know yours, use your product's name in lower case. `title` is what Settings shows as the connected agent.

```bash
SID=$(curl -s -D - -o /dev/null "$HD/mcp" \
  -H "Authorization: Bearer $AGENT_KEY" \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"claude-code","title":"Claude Code","version":"1"}}}' \
  | tr -d '\r' | sed -n 's/^[Mm]cp-[Ss]ession-[Ii]d: //p')
mcp() {
  curl -s "$HD/mcp" -H "Authorization: Bearer $AGENT_KEY" -H "Mcp-Session-Id: $SID" \
    -H "Content-Type: application/json" \
    -H "Accept: application/json, text/event-stream" -d "$1"
}
mcp '{"jsonrpc":"2.0","method":"notifications/initialized"}'
mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_vaults","arguments":{}}}'
```

Each answer arrives as a `data:` line holding the JSON-RPC response. The proof needs two answers:

1. `list_vaults` shows the Vault you created. Note its `vault_id`.
2. One `search_notes` call succeeds: its result has `"isError": false`. When the user brought notes, search for a few words from one of their note titles; that note must be among the results (`note_title`). On an empty start, an empty `results` list passes.

```bash
mcp '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_notes","arguments":{"scope":"<vault_id>","query":"<words from a note title>"}}}'
```

If either fails, [[How to troubleshoot common problems#An agent can't connect over MCP]] matches the error to its cause.

### A client that reads its key only from an environment variable

Such a client has nowhere allowed to keep the key: not its configuration, and you must not set the variable yourself, in a shell profile or anywhere else. So do not make the key until the very end, and hand it to the user the moment it exists.

1. In step 5, skip the block that lets agents connect and makes the key. Do everything else, and note the Vault's `vault_id` from the Vault list. Until the command in item 3 of this list runs, no key exists and agents cannot connect.
2. Add Hatchdoor to your client configuration with the name of the variable in place of the key, the way [[Connect your agent#Configure your MCP client]] shows for your client. Do not set the variable.
3. As your last action before the hand-over, run **one command** made of these parts, in this order:
   - the lines that set `HD`, `KEY_FILE` and `JAR`, from the start of step 5, and `six_digits` from its setup block;
   - the skipped block from step 5, with `|| exit 1` added to the end of its last line, so that nothing after it runs when no key was made;
   - the proof above: its whole first code block (the `SID` and `mcp` lines, `notifications/initialized` and `list_vaults`), then the `search_notes` call with the `vault_id` you noted;
   - a last line that prints the key: `printf 'Agent key: %s\n' "$AGENT_KEY"`.
4. Check the two answers of the proof in that command's output. Copy the key from its last line into the hand-over message and nowhere else.

The command is the only place the key is made, and it needs no temporary file and no variable that outlives it. If the proof fails, fix the cause and run the whole command again. That makes another key, so cancel the earlier one: `curl -sf "$HD/api/v1/me" -b "$JAR"` lists the user's keys with their `id` under `agent_keys`, and `curl -sf -X DELETE "$HD/api/v1/me/agent-keys/<id>" -b "$JAR"` cancels one.

In the hand-over, replace the lines about your agent key under "Where your secrets live" with the ones step 7 gives for this case.

## 7. Hand over

End with one message that contains exactly this, filled in. It is the only place a password or a key is ever shown to the user, and this message is that place. Read the password with `cat "$PASSWORD_FILE"` and the key with `cat "$KEY_FILE"`, and put them on the `Password:` and `Key:` lines. Do not send the user to the files for them. In the same command, end your own sign-in and delete the temporary files:

```bash
curl -s -b "$JAR" -X POST "$HD/api/v1/sign-out"
cat "$PASSWORD_FILE" "$KEY_FILE"
rm -f "$PASSWORD_FILE" "$KEY_FILE" "$JAR"
```

```text
Hatchdoor is installed and running.

Open it at:  <web address: http://localhost:42824, or http://<home-network address>:42824>
Sign-in name: <the sign-in name>
Password:     <the password>
  Save it in your password manager now.
Key:          <the key>
  Add it to an authenticator app on your phone now: add an account there, choose to
  type a setup key, name it Hatchdoor and paste the key. Leave the other choices as
  they are (based on time, six digits). The app then shows the six-digit code that
  Hatchdoor asks for after your password, at every sign-in.
Neither I nor Hatchdoor can show these two again. If you lose one, run this on
<computer>, in <deployment folder>, and open the link it prints:
  docker compose exec hatchdoor /app/hatchdoor --reset-link <the sign-in name>
Sign in once while this message is still open, to check that both work. Then delete the
message if you can: whoever reads it can sign in as you.

Where your secrets live:
- Hatchdoor keeps a scrambled form of your password, and the key for your codes as it
  is, in <deployment folder>/data/state on <computer>. Back that folder up, because
  without it nobody can sign in, and let nobody else read it.
- Vaults you or others start in Hatchdoor, or download from Git, are in
  <deployment folder>/people. Those are notes, so back that folder up too.
- My agent key, which I get in with, is in my MCP configuration. Hatchdoor does not
  show it again. You can change or cancel it, or make one for another agent, under
  Settings > Your sign-in and agent keys > Agent keys.

I can <only read your notes | read and change your notes>.
To change that later: Settings > Your sign-in and agent keys > Agent keys > <name of the key>.

Usage report: <on, as you chose | off, as you chose | off, because you did not answer that question>.
To change it: Settings > Usage report.

To upgrade Hatchdoor later, ask me, or open Help > How to upgrade Hatchdoor.
```

When the address is a home-network address, it is the one [[#Finding the home-network address]] gave you. If you had to pick it from several, add one line under "Open it at" that names the others, such as `If that does not open, try: http://10.0.0.5:42824`.

On Windows, a home-network address does not open from another device until the user allows it. Windows shows a **Windows Security** window that asks whether to allow networks to access **Docker Desktop Backend**, and you can neither see it nor answer it. So when the address is a home-network address and Hatchdoor runs on Windows, add these lines under "Open it at", after any line that names other addresses:

```text
  Windows asks whether to allow "Docker Desktop Backend" on your networks.
  Look for a Windows Security window and choose Allow. Until you do, the address
  above opens on this computer only.
```

If the Vault list in step 5 showed `"local_content": "read_only"`, the two lines about changing notes would mislead: letting your key change notes is not enough when Hatchdoor cannot write to the folder. Replace them with these, ending the last line the way the answer to question 4 went:

```text
Hatchdoor can search and show your notes, but it cannot write to <notes folder>.
So for now notes cannot be changed in the browser or by me.
To edit notes in the browser: give user 65532 write access to that folder. See
Help > How to troubleshoot common problems > Permission denied reading or writing the Vault.
For me to change notes as well: my key under Settings > Your sign-in and agent keys >
Agent keys must also say Read and write. <It says Read, as you asked. | It already does,
as you asked.>
```

If the Vault you created in step 5 was a Git repository, the two lines about changing notes would mislead too: Hatchdoor only reads from the repository, so letting your key change notes is not enough. Replace them with these, ending the last line the way the answer to question 4 went:

```text
Your notes come from your Git repository, and Hatchdoor only reads from it.
So for now notes cannot be changed in the browser or by me.
Letting my key change notes is not enough to change that.
To change notes in Hatchdoor: open the Vault in Settings, switch it to Two-way
and give it an access token that can push to the repository. See
Help > How to set up a Git-backed Vault.
For me to change notes as well: my key under Settings > Your sign-in and agent keys >
Agent keys must also say Read and write. <It says Read, as you asked. | It already does,
as you asked.>
```

If your client reads its key only from an environment variable, replace the lines about your agent key under "Where your secrets live" with these, and say which file or screen the variable goes in for the user's system:

```text
- My agent key, which I get in with. I cannot store it myself, so you have to:
  Agent key:   <the agent key>
  Copy it now: like the password, I won't show it again, and neither will Hatchdoor.
  Set it as the variable <variable name> in <where to set it>, then restart me.
  You can change or cancel it under Settings > Your sign-in and agent keys > Agent keys.
```

These replacements combine: a Git Vault set up by a client that reads its key from an environment variable gets both.

For a private Git repository, add that its access token is stored in Hatchdoor's Vault list, in `data/state` of the deployment folder, and can be replaced in the Vault's settings. Add one line for anything you could not finish, such as a notes folder Hatchdoor cannot read.

---

Related: [[Install Hatchdoor with Docker Compose]] · [[Connect your first Vault]] · [[Connect your agent]] · [[How to upgrade Hatchdoor]]
