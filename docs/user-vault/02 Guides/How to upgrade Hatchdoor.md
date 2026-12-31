---
tags: [type/how-to, topic/installation]
---

# How to upgrade Hatchdoor

Upgrading means downloading the newer Hatchdoor image and restarting the container on it. Your notes, your Vault list, your settings and the downloaded search model all live in folders outside the container, so they carry over untouched. Hatchdoor never upgrades itself: you decide when.

Before you upgrade, read the release's notes on the [GitHub releases page](https://github.com/BatterWorks/Hatchdoor/releases). A release that needs something from you says so first, under **Action needed**.

## Upgrade with Docker Compose

Open a terminal in the folder that holds your `compose.yaml` (the one you made in [[Install Hatchdoor with Docker Compose]]) and run:

```bash
docker compose pull
docker compose up -d
```

The first command downloads the newest image for the tag your `compose.yaml` names. The second restarts Hatchdoor on it. Give it a minute: it waits for any Git sync in progress to finish before it stops, then starts again and checks your Vaults. Open the web address you normally use and carry on.

If your `compose.yaml` names a fixed version, such as `battermanz/hatchdoor:2.7.0`, change that line to the new version first. The `latest` tag always means the newest release. Podman users run the same two commands with `podman compose`. Docker and Podman use the same image and tags. If your `image:` line still names a `podman-` tag, drop that prefix, so `podman-latest` becomes `battermanz/hatchdoor:latest`: the `podman-` tags stopped at 2.11.0 and get no new versions.

Want to go back? Put the previous version in the `image:` line and run the same two commands. Your notes are plain Markdown files, so no version can lock you out of them. Leaving a nightly build may also need the backup you made before switching to it: see [[Install Hatchdoor with Docker Compose#Go back from a nightly]].

## Before you update to 3.0

Hatchdoor 3.0 is the next major release. In 3.0 each person signs in as themselves, and the one web token everybody shares goes away. That holds when you use Hatchdoor alone too.

The update itself needs no step on the server beyond the usual upgrade above, and your notes and Vaults stay where they are. An install on 2.4.x or earlier takes the [[How to upgrade Hatchdoor#Coming from 2.4.x or earlier|two-step route]] below.

When people get Vaults of their own on your server, 3.0 needs one more folder. That can wait until after the update: [[Install Hatchdoor with Docker Compose#Add the people folder to an older install]].

3.0 asks three things of you:

- **HTTPS, if you reach Hatchdoor from the internet.** Have it in place before you update, because 3.0 refuses plain HTTP from outside your home network, for browsers and agents alike. A reverse proxy or a tunnel in front of Hatchdoor adds it. Then tell 3.0 its address with `HATCHDOOR_TRUSTED_PROXY` in `.env`, which 2.x ignores: [[Install Hatchdoor with Docker Compose#Behind a reverse proxy]]. While you are on 2.x, HTTPS alone is not enough: keep Hatchdoor behind a VPN or another service with its own sign-in. Plain HTTP keeps working at home and over a VPN such as Tailscale.
- **A sign-in, the first time you open 3.0.** Use a browser where you are already signed in to Hatchdoor. It shows a setup page, where you choose a sign-in name and a password and set up an authenticator code, a six-digit code from an app on your phone. Do this yourself, because the first person through that page becomes the admin, who manages Hatchdoor and the people in it. An install without a web token gets there through a one-time setup link instead, which 3.0 writes to its [[Understand where your data lives|state folder]]. The link works for 24 hours, and a command on the server prints a fresh one.
- **An agent key for each agent, within 30 days.** The MCP password your agents use today keeps working for 30 days from the first start of 3.0, with no change to their settings. After that it stops, and an agent without a key of its own is refused. You make the keys in 3.0.

Going back from 3.0 to 2.x will take one step more than changing the `image:` line. This page will give the steps when 3.0 comes out.

### Stay on 2.x

The `latest` tag moves to 3.0 when 3.0 comes out, and the next `docker compose pull` then downloads it. So does a tool that updates your containers for you. To stay on 2.x, name a 2.x version in your `compose.yaml` before that. Change this line:

```yaml
    image: battermanz/hatchdoor:latest
```

to this one:

```yaml
    image: battermanz/hatchdoor:2.12.1
```

Then run `docker compose pull` and `docker compose up -d`. Hatchdoor stays on that version until you change the line again. When you are ready for 3.0, set it back to `latest` and run the two commands once more.

The `nightly` tag does not stay on 2.x: it follows the development version, where 3.0 is built.

## Coming from 2.4.x or earlier

Hatchdoor 2.8.0 and later upgrade directly only from 2.5.0 or later. An install still on 2.4.x or earlier takes two steps:

1. Set the `image:` line to `battermanz/hatchdoor:2.7.0`, on Podman too, run the two commands above and open Hatchdoor once. That release moves your single Vault into the Vault list.
2. Set the `image:` line back to `latest`, or to the version you want, and run the two commands again.

If you skip the first step, an install that used Git sync refuses to start and changes nothing; [[How to troubleshoot common problems#Hatchdoor won't start]] shows the log line. An install that never used Git sync opens with no Vaults instead. Its notes are untouched, and you add their folder as a Vault yourself, as in [[Connect your first Vault]]. The [legacy single-Vault upgrade guide](https://github.com/BatterWorks/Hatchdoor/blob/main/docs/migrations/legacy-single-vault.md) in the repository has the details.

## What you see after an upgrade

The first time you open Hatchdoor in a browser after an upgrade, a **What's new** window lists what changed in every release since that browser last showed it, with anything that needs action pinned at the top. Click **Got it** and it stays away in that browser until the next upgrade. A fresh install never shows it.

The same list is in Help, on the [[What's new]] page, whenever you want to read it again.

## Ask your agent to upgrade Hatchdoor

An agent with a terminal on the machine running Hatchdoor, such as Claude Code or Codex, can do the upgrade for you. Give it this sentence:

> Upgrade my Hatchdoor: in the folder with its compose.yaml, read the newest release notes at https://github.com/BatterWorks/Hatchdoor/releases and tell me about anything marked Action needed before you start, then run `docker compose pull` and `docker compose up -d`, and check that the web address answers again.

The agent needs no Hatchdoor token for this: it works with Docker, not with your notes. An agent that only reaches Hatchdoor over MCP cannot upgrade it, because MCP gives no access to Docker.

## Hear about new releases

Hatchdoor can tell you when a newer release is out. This is off until you turn it on, in **Settings** → **Updates** → **Tell me about new releases**, or by setting `HATCHDOOR_UPDATE_CHECK_ENABLED=true` in your `.env`.

While it is on, Hatchdoor asks GitHub's public list of Hatchdoor releases once a day whether a newer one exists. The request carries your server's IP address, as any web request does, and the user-agent `Hatchdoor`. Nothing else goes with it: not your version, your notes, your Vaults, your settings or any token.

When a newer release exists, a line at the top of the page tells the admins that **Hatchdoor 2.9.0 is available** (with the real version number), with a **What's new** link to that release's notes on GitHub and a **How to upgrade** link back to this page. Close it with **×** and it stays closed in that browser until the next release comes out. If GitHub cannot be reached, the line goes away and Hatchdoor tries again the next day.

Turning it off stops the daily request at once, with no restart. A public demo instance never checks.
