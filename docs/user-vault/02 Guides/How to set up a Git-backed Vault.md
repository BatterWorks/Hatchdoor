---
tags: [type/how-to, topic/vaults, topic/git]
---

# How to set up a Git-backed Vault

Git keeps a history of every change to your notes and can sync them with a copy elsewhere, such as GitHub, GitLab or your own Git server. A Git-backed Vault lets Hatchdoor do that for you: it records your changes and, if you want, pulls and pushes them on a schedule.

This page sets one up from **Settings** in the browser. An agent can do the same over MCP; see [[MCP tools reference]] and [[HTTP API reference]]. If you only want a plain folder with no Git at all, [[Connect your first Vault]] is the shorter path.

## Pick the right starting point first

Three questions decide which option you want. Answer them before you open the form:

- **Does this Vault need version history or a remote at all?** If not, you don't need this page: see [[Connect your first Vault]].
- **Do you already keep this folder in Git yourself, on the same machine Hatchdoor runs on?** Then an admin has to connect it. Choose **A folder on this server**, then pick a Git behaviour (**Local history**, **Pull-only**, or **Two-way**). Hatchdoor uses your existing working copy in place. It never clones it.
- **Is the source of truth a remote repository you don't have checked out locally?** Choose **A Git address**. Hatchdoor downloads the repository and looks after that copy. Anyone can do this, admin or not.

## Create the Vault

### From a Git address

1. Open **Settings** → **Add a Vault** and enter a **Name**. It becomes the name of a folder too, so it cannot have a slash in it or start with a dot.
2. Under **Start from**, choose **A Git address**.
3. Enter the **Repository URL**, and an **Access token** if the repository needs a sign-in.
4. Select **Create Vault**.

Hatchdoor downloads the repository into a folder with that name in your home folder. The page says **Downloading** until it is done. On a server without a people folder only an admin can do this, and the copy goes into Hatchdoor's state folder.

The Vault starts as **Pull-only**, on the branch the repository opens with, and checks once a day. To push your changes back, use another branch or a folder inside the repository, or check more often, change it afterwards on the Vault's page: see [[#Editing an existing Vault's Git settings]].

### From a folder on this server

For admins. Open **Settings** → **Add a Vault**, then:

1. Enter a **Name**.
2. Optionally fill **Ignore these files and folders** with comma-separated patterns to leave out of this Vault's search.
3. Under **Start from**, choose **A folder on this server**.
4. Pick the folder from the **Folder** list, as in [[Connect your first Vault]]. The list shows only folders Hatchdoor can see.
5. Under **Git behaviour**, choose one of the options below.
6. If the behaviour you chose talks to a remote, fill in the fields that appear: **Repository URL**, optionally **Branch** and **Folder within the repository**, **Sign-in**, and the **Sync schedule**.
7. Select **Create Vault**.

## The four Git behaviours

| Behaviour | What it does | Available on |
| --- | --- | --- |
| **No Git** | Nothing. A plain folder with no history and no remote. | Any Vault but one in the state folder |
| **Local history** | Hatchdoor commits your changes locally, shortly after you stop writing. Never contacts a remote. | Any Vault but one in the state folder |
| **Pull-only** | Fetches from the remote on the sync schedule and sends nothing back. The Vault refuses every write, so Hatchdoor never commits on it. | Any Vault |
| **Two-way** | Commits your changes locally, and fetches from and pushes to the remote on the sync schedule. | Any Vault |

You choose one when you connect a folder, and change it later on the Vault's page. A new empty Vault starts with **No Git** and a Vault from a Git address with **Pull-only**. "In the state folder" means a repository Hatchdoor downloaded before version 3.0, or on a server without a people folder.

Hatchdoor commits a few seconds after the writing stops, so one commit usually holds several saves. Sending those commits to a remote is a separate step that follows the sync schedule, so on Two-way your local history is current well before the remote sees it. The subject names the first few writes it recorded and how many files they touched, and the body has a line for each write with who made it. An agent connected over MCP can add a summary to every write, and the history then says why each note changed. A commit made up only of edits you made in the Vault folder yourself keeps the generic `hatchdoor: vault update`.

### Where each change came from

A commit has one line for each change made through Hatchdoor, in the order they were made, and each line names who made it:

```
hatchdoor: update "Roof", create "Shopping" (2 files)

- update "Roof": anna
- create "Shopping": marie, key "Cursor on the desktop": Start the list for Saturday

Hatchdoor-Origin: web
Hatchdoor-Origin: mcp/cursor-vscode
```

- `anna` is the sign-in name of somebody who made the change in the web app.
- `marie, key "Cursor on the desktop"` is an agent that works for marie, with the name of its [[The security model#Agent keys|agent key]].
- `key "Shared token from 2.x"`, without a person, is an agent that still uses the password all agents shared on 2.x: [[The security model#The shared token from 2.x]].
- What follows after that is the summary the agent gave, if it gave one.

Both names are the ones of that day. When somebody or a key gets another name later, the lines already written stay as they are. An admin can look up the old name in the [[The security model#What is on disk|activity record]].

Hatchdoor remembers up to 200 changes per Vault while they wait for a commit, and forgets them when it restarts. A change it no longer remembers is still committed, without its line.

> [!warning]
> On a Vault that syncs with a Git server, these lines go there with the notes. Whoever can read the repository can read the sign-in names and the names of the agent keys.

The author of every commit is the **commit identity** of the Vault, whoever made the changes. One commit can hold the changes of several people, and Git knows one author.

The commit ends with one `Hatchdoor-Origin:` line for each way its changes came in:

| Value | The commit holds |
|---|---|
| `web` | A change made in the web UI, or by a script that signs in the way the web UI does. |
| `mcp/<name>` | A change made by an agent over MCP. `<name>` is the name the agent's app gave, such as `mcp/claude-code`. |
| `mcp` | A change made over MCP by an app that gave no name. |
| `unknown` | At least one changed file that Hatchdoor has no record of writing, so no line says who did it. Usually an edit made in the Vault folder itself, in Obsidian for instance. A change it no longer remembers shows up the same way. |

A commit that holds changes from several places has one line for each, and `unknown` comes last. The name in `mcp/<name>` is a label the agent's app chooses for itself, and nothing stops one from giving another's name. It helps to tell two apps apart that share one key. Who made a change is in the lines above: Hatchdoor checked that sign-in or that key.

Merge commits made during a sync carry none of these lines. Commits made before version 3.0 have a line only for each summary, and name nobody.

A Vault with **No Git** keeps no record of who changed what, and its page in Settings says so under **Git behaviour**. **Local history** starts one from then on.

Choosing Local history for a folder that is not a Git repository yet creates the repository there when you save, with no commit of its own. A folder inside another Git repository gets a repository of its own, nested in that one. Turning a Local history Vault back on never creates a repository: if its `.git` folder is gone, for example because the drive it lives on is not mounted, the Vault stays off and says so. The next change Hatchdoor commits starts the history. A folder that is already a Git checkout keeps its repository and history. If the `.git` folder disappears while the Vault is running, Hatchdoor commits nothing, not even into a repository the folder sits inside, and the console reports the repository missing (see [[How to troubleshoot common problems#Git sync is failing]]).

> [!warning]
> Local history creates a hidden `.git` folder inside the Vault's notes folder to hold its history, and that folder only grows: every image and PDF ever attached stays in it, even after you delete the file from the Vault. On a Vault with large attachments, choose Local history only if you accept that growth.

### Deleting a note keeps it in Git

On Local history and Two-way, deleting a note commits it as a move into the hidden `.hatchdoor-trash` folder, so the note stays in the repository. On Two-way it also reaches the remote at the next push and every clone of it, which is what lets you get it back from another device. **Undo** in the browser is recorded like any other change and moves the note back, so the history shows the delete and then the undo. The note was in the history from its first commit anyway. Nothing in Hatchdoor removes a note from the remote or from its Git history: to remove it for good, rewrite the repository's history yourself, outside Hatchdoor. If your own `.gitignore` lists `.hatchdoor-trash`, the commit records a plain deletion instead, and the note survives only in the history.

## The shared remote fields

These appear when the behaviour you chose talks to a remote, which is **Pull-only** or **Two-way**, for a folder or a downloaded repository. When you add a Vault from a Git address, only the first and the token are asked, and the rest is on the Vault's page afterwards:

- **Repository URL**: required for Pull-only and Two-way. Local history does not ask for it, having nothing to fetch or push. Hatchdoor cannot clone a repository whose history holds a file of 2 GiB or more, even a deleted one, and a Two-way Vault leaves a file that large out of its commits (see [[How to troubleshoot common problems#Git sync is failing]]).
- **Branch** (optional): leave blank to track the remote's default branch. A name Git does not allow, such as `a..b`, is refused when you save, and a branch the remote does not have stops the Vault with **branch not found** instead of retrying.
- **Folder within the repository** (optional): leave blank to use the repository root as the Vault.
- **Sign-in**: **No sign-in** for a public repository, or **Access token** for a private one. The token works over HTTPS only, is never shown again once saved, and is stored apart from every other secret Hatchdoor holds. Hatchdoor sends it only to the host and port in the **Repository URL**, so a remote that redirects elsewhere never receives it.
- **Sync schedule**: how often Hatchdoor checks the remote when you don't sync by hand. Hatchdoor cannot be told when something is pushed, so it has to ask. It can be anything from 1 minute to 1440 minutes (24 hours). The default is the slowest, once a day, so set a shorter interval for a Vault you want kept current. An agent or a script can set a longer one, which stays as it is until you change this field.

The schedule is measured from the Vault's last completed check and survives a restart: Hatchdoor remembers when each Vault last checked, so a restart or a redeploy resumes the countdown and does not start a new one. A Vault already past its interval when Hatchdoor starts syncs straight away, and one still inside its interval waits out the rest, unless its last check failed for a passing reason, such as an unreachable remote: that one is tried again straight away.

A shorter schedule also applies to the check the Vault is already waiting on. Change a Vault from daily to hourly and its next check moves to an hour after its last one, which may be now. A longer schedule leaves the pending check where it is and applies after it, so a check the Vault was about to make is never pushed back.

The exception is a Vault that is currently retrying a failure. After a check fails for a reason worth retrying, such as a remote that was briefly unreachable, Hatchdoor schedules the retry itself, seconds away and not on your schedule. Shortening the interval leaves that retry alone, so a failing remote is not hit more often. If you shorten the schedule of a Vault showing `unavailable` and its next check does not move, the retry is in progress and your edit was not ignored. The new schedule applies once a check succeeds.

## Editing an existing Vault's Git settings

Open the Vault from **Settings**. Its page has a **Save Vault** button in the header, which you can press once something on the page has changed. On a Vault with Git it also has a **Sync** console, which shows whether the last sync went through and has a **Sync now** button, or **Try again** after a failure.

Two kinds of edit behave differently:

- **Ordinary edits** save at once with **Save Vault**: the name, ignored patterns, archive folder, commit identity, sync schedule, or a switch between Pull-only and Two-way on the same repository. If the last sync failed, that switch syncs again at once, because a failure in one of them may not be one in the other.
- **Identity changes** point the Vault at different content: a different repository URL, branch or folder within the repository, or turning Git on or off. The three fields are there with **Pull-only** or **Two-way** chosen. On a Vault that comes from Git they are read-only until you select **Edit**. With **Local history** they cannot be edited, and the page shows as text the ones the Vault already has. Saving an identity change shows a confirmation first:

> [!note]
> "This runs as one step: the Vault pauses, the change saves, and the Vault starts back up. It stays out of the sidebar and All Vaults for that moment." Confirming also clears any stored sign-in token, even if you didn't touch it, so sign in again afterward if the Vault still needs one. If you're moving into Local history, the disk-growth warning above appears again in the same confirmation.

On a Vault that Hatchdoor downloaded, a new repository URL, branch or folder means a new clone. Before saving, Hatchdoor commits the notes the old checkout has not committed yet and moves that checkout, whole, into `vaults/<Vault ID>/retired-checkouts/<date and time>` in its state folder. When the Vault starts back up it clones the new repository straight away, not at its next scheduled sync, and shows as waiting for its first sync until the clone is done. Syncing carries on from there on the usual schedule. Nothing is deleted. If Hatchdoor stops halfway, killed or by a power cut, its next start either finds the change saved and leaves it, or puts the old checkout back where it was. Commits the old remote never received exist only in that archived copy. In Settings, the message after saving says how many there are and where the copy is; an agent's `edit_vault` reports the same in its `retired_checkout` field. If the old notes cannot be committed, or the old checkout no longer matches what Hatchdoor cloned, the change is refused, nothing moves, and the message says why. In Settings, what you typed stays in the fields so you can correct it. [[How to troubleshoot common problems#Git sync is failing]] covers both. This applies even when the new URL names the same repository spelled differently.

If the last step, starting the Vault again, fails, the Vault stays paused and hidden. A banner appears with a **Try to bring this Vault back** button that retries that step alone.

## If a commit or a sync fails

Every Git-backed Vault has a console on its Settings page. On a Vault with a remote it is headed **Sync** and its button reads **Sync now**; on a Local history Vault it is headed **History** and reads **Commit now**, because there is nothing to sync with. Either way it reports what happened in words and not as a code: a rejected sign-in, an unreachable remote, local edits Hatchdoor cannot reconcile, or commits on a Pull-only Vault that it is not allowed to push. Each failure message says what happened, says nothing was lost, names what clears it, and ends in **Try again**. While a new Vault downloads its repository for the first time, the console reads **Downloading**. When a sync is on its way and none has reported yet, as after a switch between Pull-only and Two-way that followed a failure, it reads **Syncing**.

One failure happens while setting a Vault up: a repository that downloaded into the state folder without error but could not be moved into place. The message gives the underlying error. A common cause is the filesystem, since installing the checkout needs the same single-step file swap a note save needs (see [[Install Hatchdoor with Docker Compose#If your filesystem cannot swap two files in one step]]). If a restart or a dropped connection interrupts a clone, the next attempt removes what it left behind and clones again. You have nothing to clean up. See [[How to troubleshoot common problems]].

A sync with a remote never hangs. A remote that takes more than 15 seconds to connect, or sends nothing for 120 seconds during a transfer, is reported as unreachable and retried. A conflict with the remote leaves the checkout exactly as it was, with no conflict markers in your notes and no extra copies of them, and a push the remote refuses, because of a protected branch or a server-side hook for example, is reported as a failure with the remote's reason. Either failure stays on the Vault's console while Hatchdoor keeps committing your saves locally. Only a successful sync clears it, and a successful commit does not. On a Two-way Vault, a conflict can be resolved without access to the server: **Publish my side to a branch** on the Vault's page pushes Hatchdoor's side to a branch on the remote for you to merge there. A note in a path the checkout's ignore rules cover is never committed, and a sync never overwrites or deletes it either: if the remote brings a file in its way, the sync stops on a conflict that names the note, and publishing a branch does not resolve that one. The same goes for a note you hid from Git with a sparse checkout or `git update-index --skip-worktree`: Hatchdoor never commits its edits, or its absence from the disk. When the remote changes one that is missing from disk, the change goes into the repository and the file stays off the disk; when it is still on disk, the sync stops and names it. [[How to troubleshoot common problems]] lists each failure and its fix.

After a failed commit Hatchdoor waits five minutes before trying again on its own, however much you write meanwhile, so a standing problem doesn't fill the log with the same error. Fix the cause and it resumes by itself. Press **Commit now** or **Try again** if you do not want to wait.

---

Related: [[Connect your first Vault]] · [[Install Hatchdoor with Docker Compose]] · [[HTTP API reference]]
