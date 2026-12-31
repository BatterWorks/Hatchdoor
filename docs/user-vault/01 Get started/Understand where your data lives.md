---
tags: [type/tutorial, topic/data-safety]
---

# Understand where your data lives

Your notes are the only thing you cannot get back if you lose them, so they are what to back up. Everything else Hatchdoor keeps is either small settings worth keeping, or search data it can rebuild from your notes.

Each row below is a folder on the computer running Hatchdoor. The defaults are relative to the folder holding your `compose.yaml`.

| Folder (setting in `.env`) | What is in it | What to do with it |
| --- | --- | --- |
| Your notes (`HOST_VAULT_PATH`, default `./vault`) | Your Markdown notes and their attachments | Back it up. This is your data. |
| `./data/state` (`HOST_STATE_PATH`) | The list of your Vaults (`vaults.json`), including any Git sign-in tokens, plus two small bookkeeping files: `vault-runtime.json` (when each Git-backed Vault last checked its remote) and `instance.json` (which version ran before this one, which agent last connected, with the update check on, the newest release it found, and, with the usage report on, its install ID, the last day each part of Hatchdoor was used and when the last report was sent). The clones Hatchdoor makes of managed Git Vaults are in its `vaults` folder. The others are about signing in: `people.json` (who can sign in, with a scrambled form of each password that cannot be turned back, the key behind each person's sign-in codes, which is readable, which devices they have used, the names people had before, the groups and who is in them, and a scrambled form of each invite link and reset link that still waits), `vault-access.json` (who owns each Vault and who it is shared with), `sign-ins.json` (which browsers are signed in and from what address, with each sign-in scrambled the same way), `reset-links.json` (the same scrambled form of a reset link that the command on the server printed), `activity.jsonl` (when somebody set Hatchdoor up, signed in, joined with an invite link, used a reset link, changed how they sign in or signed out other devices, or when an admin added, renamed or removed someone, helped someone back in or changed who is an admin or who is in a group, or when a Vault was shared, that changed or ended, and from where) and, until somebody has set Hatchdoor up, `setup-link.txt` and `setup-link-fresh.txt` with the links that do | Keep it across upgrades. Back it up, and treat it as secret because it holds the keys of your sign-in codes and can hold tokens. Without `people.json` nobody can sign in. |
| `./data/cache` (`HOST_CACHE_PATH`) | The search data, which Hatchdoor rebuilds from your notes, and `settings.json` | The search data needs no backup. Keep `settings.json`. |
| `./models` (`HOST_MODELS_PATH`) | The downloaded search model and your Gemma terms choice | Keep it to avoid downloading the model again. |

> [!warning]
> `settings.json` holds your Settings, including the MCP password. It is not throwaway cache, even though it sits in the cache folder. Keep it with the rest of the deployment and protect it like a password.

Keep the `.env` file next to `compose.yaml` too. It says where your folders are.

## Deleting is recoverable

- Deleting a note moves it, together with any attachments kept in its own folder, to a hidden `.hatchdoor-trash` folder inside the Vault. For a note at the top of the Vault, an attachment another note still uses stays where it is. Links to it stay in your other notes and show as missing. Right after a delete in the browser, **Undo** on the notice puts the note and its attachments back, until you close the notice or Hatchdoor restarts. Later, or after a delete by an agent, move the note and its attachments out of the trash folder with your file manager. They keep their folders there, so `Trips/Plan.md` is at `.hatchdoor-trash/Trips/Plan.md`. Links to the note work again once it is back at its old place.
- Notes in the trash folder are left out of search.
- In a Vault that keeps Git history, the deleted note stays in the repository and its history, and on the remote when the Vault pushes to one. See [[How to set up a Git-backed Vault#Deleting a note keeps it in Git]].
- Archiving moves a note to `90-archive/` by default. You can change that folder per Vault.

## Keep Hatchdoor's data out of your notes folder

Hatchdoor refuses a Vault folder that is, contains, or sits inside its own state, cache or settings folder. That way a backup or Git history of your notes holds your notes and attachments, not search data that is rebuilt anyway.

You have finished the Get started path. Return to [[Home]] for the rest of the manual, or read [[How to upgrade Hatchdoor]] for how to keep Hatchdoor up to date.

---

Previous: [[Browse and review through the Web UI]]
Next: [[Home]]
