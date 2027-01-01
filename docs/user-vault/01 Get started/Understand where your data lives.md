---
tags: [type/tutorial, topic/data-safety]
---

# Understand where your data lives

Three things on the computer that runs Hatchdoor need a backup: your notes, the people folder and the state folder. Hatchdoor can rebuild or download the rest.

The defaults below are relative to the folder that holds your `compose.yaml`. The setting in `.env` puts a folder somewhere else.

| Folder | What is in it | What to do with it |
| --- | --- | --- |
| Your notes (`HOST_VAULT_PATH`, default `./vault`) | Your Markdown notes and their attachments | **Back it up**, and every other folder you connected as a Vault |
| The people folder (`HOST_PEOPLE_PATH`, default `./people`) | One home folder per person, with the Vaults they added by name or from a Git address, or that were given to them | **Back it up.** These are notes too |
| The state folder (`HOST_STATE_PATH`, default `./data/state`) | Who can sign in, who opens which Vault, the agent keys, the list of Vaults and your Settings | **Back it up, and keep it secret** |
| The cache folder (`HOST_CACHE_PATH`, default `./data/cache`) | The search data | No backup. [[#The cache folder can go\|You can delete it]] |
| The models folder (`HOST_MODELS_PATH`, default `./models`) | The downloaded search model and your choice about the Gemma terms | No backup. Keep it, so that the model is not downloaded again |

## Make a backup

Copy your notes, the people folder and the state folder with any tool you like, while Hatchdoor runs. There is no backup command. Hatchdoor replaces its files about people, Vaults and settings in one step each, so a copy never has half of one.

The Git history of a [[How to set up a Git-backed Vault|Git-backed Vault]] is the exception. When Hatchdoor commits at the very moment you copy, the history in the copy can be broken, though the notes in it are whole. To rule that out, run `docker compose stop` before the copy and `docker compose up -d` after it.

Copy `.env` and `compose.yaml` too. They say where your folders are, and `.env` can hold passwords of its own.

Only Hatchdoor's own user and the computer's administrator account can open the state folder and the people folder. Your backup tool needs administrator rights to read them, which is `sudo` on Linux.

> [!warning] Encrypt a backup that leaves your house
> Whoever has a copy of the state folder can read these secrets in it:
>
> - the keys behind everybody's sign-in codes
> - the Git tokens of your Git-backed Vaults, and the secret of a sign-in service
> - a setup link that nobody has used yet
> - after an update from 2.x, the MCP password your agents shared, when you had saved it in Settings. It is in `saved-copies`, and it opens your notes for 30 days after the update.
>
> Everybody's own password, the agent keys you make in 3.0 and the sign-ins are in it only in a scrambled form that cannot be turned back. Give nobody else the state folder, and encrypt each copy you keep in the cloud or at somebody else's place. Most backup programs have a setting for that.

## Put a backup back

Put back only what you lost. Notes on their own bring back no password and no key, and Hatchdoor reads them again by itself. That holds for the people folder too: put back the one Vault or home folder that is missing, because everybody's newer notes are in the others. Hand what you put back there to Hatchdoor's user, such as `sudo chown -R 65532:65532 people/lotte`.

The commands below are for the state folder on Linux, with a backup in `/mnt/backup`. If you set `HOST_STATE_PATH`, use that folder in place of `data/state`.

1. Stop Hatchdoor with `docker compose stop`.
2. If the folder is still there, set it aside. Do not write over it.

   ```bash
   sudo mv -T data/state data/state-before
   ```

   If it says "Directory not empty", there is a `state-before` from an earlier time, and it can have your newest notes. Leave it, and use another name here and in steps 4 and 6, such as `state-before-2`.

3. Put the one from the backup in its place, and hand it to Hatchdoor's user:

   ```bash
   sudo mkdir -p data
   sudo cp -a /mnt/backup/state data/state
   sudo chown -R 65532:65532 data/state
   ```

4. If `data/state-before` has a `vaults` folder, use that one and not the one from the backup. It has the newest notes of the Vaults that Hatchdoor keeps there, and some may not be on their Git server yet.

   ```bash
   sudo mv data/state/vaults data/state/vaults-from-backup
   sudo mv data/state-before/vaults data/state/vaults
   ```

   If the first line says that there is no such folder, go on with the second. If you put a backup back more than once, the newest notes are in the `vaults` folder you used last.
5. Start Hatchdoor with `docker compose up -d`.
6. Once everything works, delete `data/state-before` and `data/state/vaults-from-backup`. The first has all the secrets of the state folder.

> [!warning] An older state folder brings back that day's passwords and keys
> The state folder of last month has the people, passwords, phones, agent keys and sharing of last month. Somebody you removed since then can sign in again, and an agent key you cancelled works again. Right after you put one back, an admin goes through this list:
>
> 1. **People and groups.** In **Settings** → **People and groups**, remove who should not be there. Check who is an admin and who is in which group, because a group can open Vaults.
> 2. **Passwords and phones.** When somebody changed a password because another person knew it, the old one works again, so they change it once more. When a phone was stolen, remove that person's code once more: [[How to get back in when you are locked out#You lost your phone]].
> 3. **Agent keys.** In **Settings** → **Agent access (MCP)**, cancel the keys you had cancelled.
> 4. **Vaults.** Open each Vault in Settings and stop the sharing you had stopped. One you gave to somebody since is on the list at its old place. One you added since is not on the list, and its folder is still on disk, so connect it again. If that folder is in `data/state/vaults`, Hatchdoor does not take it: add the Git address again, and copy over the notes that had not been pushed.
> 5. **Security.** In **Settings** → **Security**, check what you changed since, such as **HTTPS only** and the proxy you named. Then select **Sign everyone out**.

A state folder from before the update to 3.0 has no people in it. Put back under 3.0, it makes Hatchdoor do the update again: whoever finishes the setup becomes the admin, and the old MCP password works for 30 new days.

## If you lose the state folder

Your notes folders and the people folder are untouched, but Hatchdoor no longer knows the people or the Vaults. It does not start either, until you make the folder again and hand it to Hatchdoor's user. If you set `HOST_STATE_PATH`, use that folder in place of `data/state`:

```bash
sudo mkdir -p data/state
sudo chmod 700 data/state
sudo chown 65532:65532 data/state
```

After `docker compose up -d` it is a fresh install with a [[Install Hatchdoor with Docker Compose#Open the setup link|setup link]], no people and an empty Vault list. Then build it up again:

1. Add the people first. Whoever had a home folder needs the name of that folder in `people` as their sign-in name, and then gets it back. That is the name they were first added under, so somebody you renamed since can be renamed again afterwards.
2. Connect the Vaults: [[How to manage multiple Vaults]]. For one in a home folder, select **Type a path instead** and type it as Hatchdoor sees it, such as `/data/people/lotte/Garden`.
3. You own every Vault you connect. Once a person has joined, [[How to manage multiple Vaults#Give a Vault to somebody else|give them back]] theirs.

One kind of note is lost. Before version 3.0, Hatchdoor kept a Vault that it downloaded from a Git address inside the state folder, in `vaults`, and on a server without a people folder it still does. What such a Vault had not pushed to its Git server yet is nowhere else.

## The cache folder can go

Hatchdoor rebuilds the search data from your notes. To delete it, stop Hatchdoor, empty the folder and start Hatchdoor again. Search by meaning is incomplete until the rebuild is done, which takes longer the more notes you have.

On an install that comes from 2.x, the folder also has the old `settings.json`. 3.0 has its own copy in the state folder and never reads the old one again. You need it only to [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x|go back to 2.x]]. It can hold the old MCP password, so protect it like a password, or delete it once you are sure that you stay.

## What is in the state folder

You never have to open these files. This list is for anyone who wants to know what a backup holds.

**Who can sign in, and what they open**

- `people.json`: everyone who can sign in, with a scrambled form of each password and the readable key behind their sign-in codes. It also has the groups and the names people had before. For each person it has the devices they used, the account they connected at a sign-in service, and a scrambled form of an invite or reset link that still waits. After an update from 2.x it has a scrambled form of the old web token until somebody finishes the setup. Without this file nobody can sign in.
- `vault-access.json`: who owns each Vault, who it is shared with, and which folders Hatchdoor downloaded from Git itself.
- `sign-ins.json`: which browsers are signed in, and from what address.
- `agent-keys.json`: the agent keys, each in a scrambled form, with whose it is, what it may do and when it was last used. After an update from 2.x it also has the MCP password its agents shared, in a scrambled form.
- `sign-in-service.json`: the outside sign-in service an admin connected in Settings, with its readable secret.
- `reset-links.json`: a scrambled form of each reset link that the command on the server printed.
- `setup-link.txt` and `setup-link-fresh.txt`: the setup links, until somebody has set Hatchdoor up.
- `activity.jsonl`: the [[The security model#What is on disk|activity record]], which says who changed what about people, keys, Vaults and settings, and when.

**Your Vaults and settings**

- `vaults.json`: the list of your Vaults, with their readable Git tokens.
- `removed-vaults.json`: the same for each Vault that was removed and can still come back.
- `settings.json`: what you chose in Settings.
- `vaults`: the Git repositories that Hatchdoor downloaded before version 3.0 or without a people folder, and any copy it set aside when a Vault moved to another repository.

**For going back, and bookkeeping**

- `saved-copies`: what an older version needs when you [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x|go back to it]]. These copies hold the same secrets as the files they were made from. A copy from 2.x can hold the MCP password of 2.x, readable.
- `instance.json`: which version ran before this one, which agent last connected and which settings `.env` sets. It counts the wrong guesses of each of the last 30 days, and has when the server was last a [[The security model#A public demo|public demo]]. With the update check on, it has the newest release it found. With the usage report on, it has the install ID, the last day each part of Hatchdoor was used and when the last report was sent.
- `vault-runtime.json`: when each Git-backed Vault last checked its remote.
- `vaults-on-the-move.json`, `vaults-being-added.json` and `write-intents`: what Hatchdoor is in the middle of, so that it can finish after a power cut. `write-intents` can also hold a temporary file it found beside a note.

## Deleting is recoverable

- Deleting a note moves it, together with any attachments kept in its own folder, to a hidden `.hatchdoor-trash` folder inside the Vault. For a note at the top of the Vault, an attachment another note still uses stays where it is. Links to it stay in your other notes and show as missing. Right after a delete in the browser, **Undo** on the notice puts the note and its attachments back, until you close the notice or Hatchdoor restarts. Later, or after a delete by an agent, move the note and its attachments out of the trash folder with your file manager. They keep their folders there, so `Trips/Plan.md` is at `.hatchdoor-trash/Trips/Plan.md`. Links to the note work again once it is back at its old place.
- Notes in the trash folder are left out of search.
- In a Vault that keeps Git history, the deleted note stays in the repository and its history, and on the remote when the Vault pushes to one. See [[How to set up a Git-backed Vault#Deleting a note keeps it in Git]].
- Archiving moves a note to `90-archive/` by default. You can change that folder per Vault.
- Removing a Vault deletes none of its files. An admin can bring it back or delete the files for good: [[How to manage multiple Vaults#Bring a removed Vault back, or delete its files]].

## Whose folder is whose

A person's home folder is named after the sign-in name they were added under, and keeps that name when they are renamed. It stays on disk when they are removed, and nobody else gets it, with two exceptions:

- The name of somebody who was removed before they ever joined is free again. Whoever gets it gets the folder too. A Vault already in it does not open for them and stays with the admins.
- A folder that Hatchdoor has no record of, as after a lost state folder, goes to whoever gets that name.

Hatchdoor deletes no home folder. Once you are sure that nobody needs the notes of somebody who left, delete theirs yourself. First check in Settings that no Vault on the list is in that folder, because others may still use it.

## Keep Hatchdoor's data out of your notes folder

Hatchdoor refuses a Vault folder that is, contains, or sits inside its own state, cache or settings folder. The people folder and a home folder cannot be a Vault either, because the Vaults inside would be part of it. That way a backup or Git history of your notes holds your notes and attachments, not search data that is rebuilt anyway.

You have finished the Get started path. Return to [[Home]] for the rest of the manual, or read [[How to upgrade Hatchdoor]] for how to keep Hatchdoor up to date.

---

Previous: [[Browse and review through the Web UI]]
Next: [[Home]]
