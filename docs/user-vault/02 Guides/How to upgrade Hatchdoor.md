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

Want to go back? Put the previous version in the `image:` line and run the same two commands. Your notes are plain Markdown files, so no version can lock you out of them. Going back from 3.0 to 2.x takes [[#Go back from 3.0 to 2.x|one step more]], and going back to an earlier 3.x can [[#Go back to an earlier 3.x version|cost you people and keys]]. Leaving a nightly build may also need the backup you made before switching to it: see [[Install Hatchdoor with Docker Compose#Go back from a nightly]].

## Before you update to 3.0

Hatchdoor 3.0 is a major release. In 3.0 each person signs in as themselves, and the one web token everybody shares goes away. That holds when you use Hatchdoor alone too.

The update itself needs no step on the server beyond the usual upgrade above, and your notes and Vaults stay where they are. Before it changes anything, 3.0 saves what 2.x needs to run again. That copy is for going back, and is no backup. If you have no backup, [[Understand where your data lives#Make a backup|make one]] first.

If you skipped releases, 3.0 builds its search data again once. Until that is done, search by meaning finds only part of your notes.

If 2.x downloaded a Vault from a Git address, its notes are in the state folder, and stay there. What that Vault has not pushed yet exists nowhere else, so never delete the state folder to start over.

An install on 2.4.x or earlier takes the [[How to upgrade Hatchdoor#Coming from 2.4.x or earlier|two-step route]] below.

When people get Vaults of their own on your server, 3.0 needs one more folder. That can wait until after the update: [[Install Hatchdoor with Docker Compose#Add the people folder to an older install]].

3.0 asks three things of you:

- **HTTPS, if you reach Hatchdoor from the internet.** Have it in place before you update, because 3.0 refuses plain HTTP from outside your home network, for browsers and agents alike. A reverse proxy or a tunnel in front of Hatchdoor adds it. Then tell 3.0 its address with `HATCHDOOR_TRUSTED_PROXY` in `.env`, which 2.x ignores: [[How to put Hatchdoor on the internet]]. While you are on 2.x, HTTPS alone is not enough: keep Hatchdoor behind a VPN or another service with its own sign-in. Plain HTTP keeps working at home and over a VPN such as Tailscale.
- **A sign-in, the first time you open 3.0.** Use a browser where you are already signed in to Hatchdoor. It shows a setup page, where you choose a sign-in name and a password and set up an authenticator code, a six-digit code from an app on your phone. Do this yourself, because the first person through that page becomes the admin, who manages Hatchdoor and the people in it. If somebody else went first, [[How to get back in when you are locked out#The wrong person became the admin|take the role back]]. [[#Open the setup page after the update]] has the other ways to get there.
- **An agent key for each agent, within 30 days.** The MCP password your agents use today keeps working for 30 days from the first start of 3.0, with no change to their settings. After that it stops, and an agent without a key of its own is refused. You make the keys in 3.0: [[#Give each agent its own key]].

Leave the `HATCHDOOR_WEB_BEARER_TOKEN` and `HATCHDOOR_MCP_BEARER_TOKEN` lines in `.env`. The first opens the setup page, 2.x needs both if you go back, and neither keeps 3.0 from starting. 3.0 keeps what it needs of them from its first start. Once the setup is finished and you are sure that you stay on 3.0, you can delete both.

### Open the setup page after the update

Until somebody finishes the setup, 3.0 opens the setup page in one of three ways:

- **In a browser that was signed in to 2.x**, by itself. It can show the old page for a few seconds first. If it stays on **Access token required**, reload the page.
- **In any other browser**, once you type the old access token. That is the value of `HATCHDOOR_WEB_BEARER_TOKEN` in the `.env` file next to your `compose.yaml`, as it was when 3.0 first started. An install that had none skips this page.
- **With the setup link**, which 3.0 also writes to its [[Understand where your data lives|state folder]]: [[Install Hatchdoor with Docker Compose#Open the setup link]]. The link works for 24 hours, and a command on the server prints a fresh one.

Whoever finishes the setup owns every Vault that is on the list. The Vaults keep their folder, name and Git settings. From then on the old access token opens nothing.

### Give each agent its own key

On 2.x all your agents shared one MCP password. 3.0 keeps it as an agent key called **Shared token from 2.x**, which works from the first start, also while nobody has finished the setup. It stops 30 days after that first start. An install where agents were switched off gets no such key.

What it may do comes from **Let assistants change notes** as it was on 2.x. When that was on, the key is at **Manage**: your agents read, write and manage the Vaults as before. When it was off, the key only reads. Two things are left to an admin: choosing the search model, and, once the setup is finished, downloading a Vault from Git while the server has no [[Install Hatchdoor with Docker Compose#Add the people folder to an older install|people folder]].

Whoever finishes the setup finds the key among their own, with the same end date:

1. Open **Settings** → **Your sign-in and agent keys** → **Agent keys**. A line at the top says on which day the shared token stops.
2. [[Connect your agent#Set it up in Settings|Make a key]] for each agent and put it in that agent's settings in place of the MCP password.
3. When every agent has its own, select **Shared token from 2.x** and cancel it, or let it end by itself.

With several agents you can hand most of this over. Make one agent a key at **Admin**, and ask it to make a key for each of the others and to cancel the shared token when they all have theirs. It can make keys up to **Manage**, and Hatchdoor tells you about each at your next visit. Cancel its admin key afterwards if you have no more use for it.

You can only take away from the shared token: end it sooner, let it do less, let it reach fewer Vaults, or cancel it. Nothing makes it last longer, and it never comes back. An agent that connects with it is told the date, and that it should ask you for a key of its own. After that date it is refused with the same advice.

Hatchdoor cannot tell which of your agents used the shared token. A change made with it is in the Git history and the activity record as **Shared token from 2.x**, without a person.

### Go back from 3.0 to 2.x

Before 3.0 changes anything, it saves a copy of what 2.x needs in `data/state/saved-copies`, in a folder named after the version you left and the moment, such as `2.12.1_20270115T080000Z`. A release before 2.8.0 is called `2.7-or-older`. The three newest copies are kept. They hold your tokens, so treat them as secret.

These commands use the default folders. If you set `HOST_STATE_PATH`, use that folder in place of `data/state`.

1. Stop Hatchdoor with `docker compose stop`.
2. List the copies with `sudo ls data/state/saved-copies`, and put the files of the newest one from 2.x back:

   ```bash
   sudo sh -c 'cp -a data/state/saved-copies/2.12.1_20270115T080000Z/[iv]*.json data/state/'
   ```

   That puts back `vaults.json`, `vault-runtime.json` and `instance.json`, as far as your version had them. The copy of `settings.json` is left out because 2.x still has its own in `data/cache`, which 3.0 never touches. If you deleted that one, copy the one from the saved copy to `data/cache/settings.json`. If you set `HATCHDOOR_SETTINGS_FILE`, or keep state and cache in one folder, both versions share one file: copy the saved one over it, which also undoes what you changed in Settings on 3.0.
3. In `compose.yaml`, name the version you left, such as `image: battermanz/hatchdoor:2.12.1`.
4. Run `docker compose pull` and `docker compose up -d`.

2.x opens with your old access token, your Vault list and your settings of the day you updated. Each browser asks for that token once more, and can show the sign-in page of 3.0 for a few seconds first. If it stays there, reload the page. Every change to your notes stays. What you did to the Vault list in 3.0 is undone: a Vault you added is not on the list, though its folder is still on disk, and a Vault you gave to somebody is still in their home folder while the list names its old place.

To return to 3.0, upgrade as usual. The people, groups, agent keys and activity record are as you left them, and so are the shares of every Vault that is still on the list. A Vault that is not, because you removed it on 2.x or had added it in 3.0, is no longer shared with anybody, and the activity record says so. Add it and share it again. A Vault you added on 2.x has no owner until an admin gives it one. What you changed in Settings on 2.x stays with 2.x, unless both versions share one settings file: then 3.0 goes on with that one, and you change its settings for signing in again. After a stay on 2.7 or older, 3.0 does not save a new copy. The 30 days of the shared MCP password still count from your first start of 3.0.

### Go back to an earlier 3.x version

Most of the time the version in the `image:` line is all that changes. It is different when a newer version keeps the files about people in a new form, which an older version cannot read. Such a version first saves a copy of them in `data/state/saved-copies`, named after the version that ran before it. No 3.x version has needed this so far.

So first go back without touching the files, and put a copy back only if the older version asks for it:

1. In `compose.yaml`, name the version you want, such as `image: battermanz/hatchdoor:3.0.0`.
2. Run `docker compose pull` and `docker compose up -d`, and open Hatchdoor. If it lets you in, you are done and nothing is lost.
3. If it says **Nobody can sign in right now**, look at the end of `docker compose logs`. When that says a file has a format this Hatchdoor does not read, nothing is damaged and you need a copy. Any other reason is in [[How to get back in when you are locked out#A damaged file stops everyone]].

To put a copy back, with your own folder in place of `data/state` if you set `HOST_STATE_PATH`:

1. Stop Hatchdoor with `docker compose stop`.
2. List the copies with `sudo ls data/state/saved-copies`. Take the one named after the version you are going back to, or else the next higher one. If all are lower, take the highest. If two have the same version, take the newest. A copy named after a 2.x version is not for this, because it has no people in it.
3. Set the newer files aside and put the files of that copy in their place, here for a copy of 3.0.0:

   ```bash
   sudo sh -c 'ls data/state/saved-copies/3.0.0_20270301T080000Z/people.json &&
     mkdir data/state/newer-version &&
     mv data/state/*.json data/state/newer-version/ &&
     cp -a data/state/saved-copies/3.0.0_20270301T080000Z/*.json data/state/'
   ```

   Put the name of your own copy in both places. If it says "No such file", the name is wrong and nothing has moved yet. If it says that `newer-version` exists, that one is from an earlier time: use another name, such as `newer-version-2`, in both places and in step 5.

   Do not skip the setting aside. One newer file that stays behind can keep everybody out. If you set `HATCHDOOR_SETTINGS_FILE`, copy the saved `settings.json` over that file as well.
4. Start Hatchdoor with `docker compose up -d`.
5. Once everything works, delete `data/state/newer-version`. It holds the same secrets as the state folder. Do not delete it before that, because it has the newest files about your people, agent keys and Vaults.

Putting a copy back loses what changed since the update about **people, agent keys and sharing**. Somebody you added is gone, and a new password is the old one again. It also brings back what you took away since: a person you removed can sign in, and a key you cancelled works. Go through the list in [[Understand where your data lives#Put a backup back]] right after.

The Vault list and Settings are those of the update too. A Vault you added since is not on the list, though its folder is still on disk, and [[Understand where your data lives#Put a backup back|the same list]] says how to get it back. One you gave to somebody or deleted is on the list at its old place. Your notes keep every change.

### Stay on 2.x

The `latest` tag moves to 3.0 with its release, and the next `docker compose pull` then downloads it. So does a tool that updates your containers for you. To stay on 2.x, name a 2.x version in your `compose.yaml`. Change this line:

```yaml
    image: battermanz/hatchdoor:latest
```

to this one:

```yaml
    image: battermanz/hatchdoor:2.12.1
```

Then run `docker compose pull` and `docker compose up -d`. Hatchdoor stays on that version until you change the line again. When you are ready for 3.0, set it back to `latest` and run the two commands once more.

The `nightly` tag does not stay on 2.x: it follows the development version.

## Coming from 2.4.x or earlier

Hatchdoor 2.8.0 and later upgrade directly only from 2.5.0 or later. An install still on 2.4.x or earlier takes two steps:

1. Set the `image:` line to `battermanz/hatchdoor:2.7.0`, on Podman too, run the two commands above and open Hatchdoor once. That release moves your single Vault into the Vault list.
2. Set the `image:` line back to `latest`, or to the version you want, and run the two commands again.

If you skip the first step, an install that used Git sync refuses to start and changes nothing; [[How to troubleshoot common problems#Hatchdoor won't start]] shows the log line. An install that never used Git sync opens with no Vaults instead, and usually with the default settings. Its notes are untouched, and you add their folder as a Vault yourself, as in [[Connect your first Vault]]. The [legacy single-Vault upgrade guide](https://github.com/BatterWorks/Hatchdoor/blob/main/docs/migrations/legacy-single-vault.md) in the repository has the details.

## What you see after an upgrade

The first time you open Hatchdoor in a browser after an upgrade, a **What's new** window lists what changed in every release since that browser last showed it, with anything that needs action pinned at the top. Click **Got it** and it stays away in that browser until the next upgrade. A fresh install never shows it.

The same list is in Help, on the [[What's new]] page, whenever you want to read it again.

## Ask your agent to upgrade Hatchdoor

An agent with a terminal on the machine running Hatchdoor, such as Claude Code or Codex, can do the upgrade for you. Give it this sentence:

> Upgrade my Hatchdoor: in the folder with its compose.yaml, read the newest release notes at https://github.com/BatterWorks/Hatchdoor/releases and tell me about anything marked Action needed before you start, then run `docker compose pull` and `docker compose up -d`, and check that the web address answers again.

The agent needs no agent key for this: it works with Docker, not with your notes. An agent that only reaches Hatchdoor over MCP cannot upgrade it, because MCP gives no access to Docker.

## Hear about new releases

Hatchdoor can tell you when a newer release is out. This is off until you turn it on, in **Settings** → **Updates** → **Tell me about new releases**, or by setting `HATCHDOOR_UPDATE_CHECK_ENABLED=true` in your `.env`.

While it is on, Hatchdoor asks GitHub's public list of Hatchdoor releases once a day whether a newer one exists. The request carries your server's IP address, as any web request does, and the user-agent `Hatchdoor`. Nothing else goes with it: not your version, your notes, your Vaults, your settings or any token.

When a newer release exists, a line at the top of the page tells the admins that **Hatchdoor 2.9.0 is available** (with the real version number), with a **What's new** link to that release's notes on GitHub and a **How to upgrade** link back to this page. Close it with **×** and it stays closed in that browser until the next release comes out. If GitHub cannot be reached, the line goes away and Hatchdoor tries again the next day.

Turning it off stops the daily request at once, with no restart. A public demo instance never checks.
