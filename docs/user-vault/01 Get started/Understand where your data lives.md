---
tags: [type/tutorial, topic/data-safety]
---

# Understand where your data lives

Your notes are the only thing you cannot get back if you lose them, so they are what to back up. Everything else Hatchdoor keeps is either small settings worth keeping, or search data it can rebuild from your notes.

Each row below is a folder on the computer running Hatchdoor. The defaults are relative to the folder holding your `compose.yaml`.

| Folder (setting in `.env`) | What is in it | What to do with it |
| --- | --- | --- |
| Your notes (`HOST_VAULT_PATH`, default `./vault`) | Your Markdown notes and their attachments | Back it up. This is your data. |
| `./people` (`HOST_PEOPLE_PATH`) | One home folder per person, named after their sign-in name, with the Vaults they added by name or from a Git address, or that were given to them | Back it up. These are notes too. |
| `./data/state` (`HOST_STATE_PATH`) | The list of your Vaults (`vaults.json`), including any Git sign-in tokens, the same for each Vault that was removed and can still come back (`removed-vaults.json`), your Settings (`settings.json`), copies of what an older version needs if you go back to it (`saved-copies`), plus a few small bookkeeping files: `vaults-on-the-move.json` (while the folder of a Vault moves to another person, or makes room for a clone from a new Git address), `vaults-being-added.json` (for a moment, while a Vault is added or becomes a clone), `vault-runtime.json` (when each Git-backed Vault last checked its remote) and `instance.json` (which version ran before this one, which agent last connected, which settings the environment sets, with a scrambled form of each value to notice a change, how many wrong guesses at a password, code, key or link there were on each of the last 30 days, who needed a code from their phone, how long a sign-in lasted and which sign-in service was connected when it last ran, with its secret in a scrambled form, when it was last a [[The security model#A public demo|public demo]] and as whom visitors looked around, with the update check on, the newest release it found, and, with the usage report on, its install ID, the last day each part of Hatchdoor was used and when the last report was sent). Its `vaults` folder has the copies of Git repositories that Hatchdoor downloaded before version 3.0 or without a people folder, and any copy it set aside when a Vault moved to another repository. Notes in there that were not pushed yet are nowhere else. The others are about signing in: `people.json` (who can sign in, with a scrambled form of each password that cannot be turned back, the key behind each person's sign-in codes, which is readable, which devices they have used, up to when each admin has seen what is new on the page **Security**, when this server was a public demo until they have read about it, the names people had before, the account each connected at a sign-in service, the groups and who is in them, a scrambled form of each invite link and reset link that still waits and, after an update from 2.x until somebody finishes the setup, one of the old web token), `vault-access.json` (who owns each Vault, who it is shared with, and which folders Hatchdoor downloaded from Git itself), `sign-ins.json` (which browsers are signed in and from what address, with each sign-in scrambled the same way), `agent-keys.json` (the keys people made for their agents: whose each is, its name, what it may do and when it was last used, with the key itself scrambled the same way, and after an update from 2.x the MCP password its agents shared, scrambled like a password), `sign-in-service.json` (the outside sign-in service an admin connected in **Settings**, with its client secret, which is readable), `reset-links.json` (the same scrambled form of a reset link that the command on the server printed), `activity.jsonl` (when somebody set Hatchdoor up, signed in, joined with an invite link, used a reset link, changed how they sign in, connected or removed an account at a sign-in service, signed out other devices, or made, changed or cancelled an agent key, or when an admin added, renamed or removed someone, helped someone back in, signed someone out or changed who is an admin or who is in a group, or when a Vault was added, removed, brought back, given away or shared, its files were deleted, it was taken off the list of removed Vaults, or a share changed or ended, or when somebody renamed, paused or resumed a Vault, changed its settings or asked for a recovery branch, or when settings of the server or its sign-in service changed, and from where) and, until somebody has set Hatchdoor up, `setup-link.txt` and `setup-link-fresh.txt` with the links that do | Keep it across upgrades. Back it up, and treat it as secret because it holds the keys of your sign-in codes and can hold tokens. Without `people.json` nobody can sign in. |
| `./data/cache` (`HOST_CACHE_PATH`) | The search data, which Hatchdoor rebuilds from your notes. On an install that comes from 2.x also the `settings.json` of 2.x | It needs no backup, and you can delete it. The old `settings.json` only matters if you go back to 2.x. |
| `./models` (`HOST_MODELS_PATH`) | The downloaded search model and your Gemma terms choice | Keep it to avoid downloading the model again. |

> [!warning]
> On an install that comes from 2.x, the old `settings.json` in the cache folder and the one in `saved-copies` can hold the MCP password of 2.x. Protect both like a password. [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x]] says what they are for.

Keep the `.env` file next to `compose.yaml` too. It says where your folders are.

## Deleting is recoverable

- Deleting a note moves it, together with any attachments kept in its own folder, to a hidden `.hatchdoor-trash` folder inside the Vault. For a note at the top of the Vault, an attachment another note still uses stays where it is. Links to it stay in your other notes and show as missing. Right after a delete in the browser, **Undo** on the notice puts the note and its attachments back, until you close the notice or Hatchdoor restarts. Later, or after a delete by an agent, move the note and its attachments out of the trash folder with your file manager. They keep their folders there, so `Trips/Plan.md` is at `.hatchdoor-trash/Trips/Plan.md`. Links to the note work again once it is back at its old place.
- Notes in the trash folder are left out of search.
- In a Vault that keeps Git history, the deleted note stays in the repository and its history, and on the remote when the Vault pushes to one. See [[How to set up a Git-backed Vault#Deleting a note keeps it in Git]].
- Archiving moves a note to `90-archive/` by default. You can change that folder per Vault.

- Removing a Vault deletes none of its files. An admin can bring it back or delete the files for good: [[How to manage multiple Vaults#Bring a removed Vault back, or delete its files]].

## Whose folder is whose

A person's home folder is named after the sign-in name they were added under, and keeps that name when they are renamed. It stays on disk when they are removed, and nobody else gets it. The one exception is the name of somebody who was removed before they ever joined. That name is free again, and whoever gets it gets the folder too. A Vault already in it does not open for them: it stays with the admins.

Hatchdoor deletes no home folder. Once you are sure that nobody needs the notes of somebody who left, delete theirs yourself.

## Keep Hatchdoor's data out of your notes folder

Hatchdoor refuses a Vault folder that is, contains, or sits inside its own state, cache or settings folder. The people folder and a home folder cannot be a Vault either, because the Vaults inside would be part of it. That way a backup or Git history of your notes holds your notes and attachments, not search data that is rebuilt anyway.

You have finished the Get started path. Return to [[Home]] for the rest of the manual, or read [[How to upgrade Hatchdoor]] for how to keep Hatchdoor up to date.

---

Previous: [[Browse and review through the Web UI]]
Next: [[Home]]
