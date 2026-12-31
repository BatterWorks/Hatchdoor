---
tags: [type/how-to, topic/vaults]
---

# How to manage multiple Vaults

You can keep several Vaults in one Hatchdoor, for example one for work notes and one for home. Each is its own folder, and you can pause or remove each one on its own. This page covers living with more than one: adding another, pausing and resuming, disconnecting and bringing back, giving one to somebody else, and asking an agent to do some of that.

Hatchdoor never picks a Vault for you: there is no "default" Vault. Agents name the Vault they mean on every call.

## Add another Vault

Everyone who signs in can add Vaults, and owns the ones they add. Nobody else can open a new Vault until you [[How to share a Vault|share it]]. Open **Settings** → **Add a Vault**, give it a name, and choose what to **Start from**:

- **A new empty Vault**. Hatchdoor makes an empty folder with that name in your home folder, your own folder on the server.
- **A Git address**. Hatchdoor downloads the repository into your home folder and keeps it up to date. [[How to set up a Git-backed Vault]] walks through it.
- **A folder on this server**, for admins only. This is for a folder that is there already, with or without Git, wherever it is. Pick it from the list, or make an empty one there with **New folder**, as in [[Connect your first Vault]]. The admin who connects it owns the Vault.

Somebody who is not an admin never sees where on the server a Vault is, and cannot choose it.

Your home folder is made for you when you are added. When Hatchdoor says there is no place for home folders yet, the server's people folder is missing. An admin sees the line to add to the setup file, and [[Install Hatchdoor with Docker Compose#Add the people folder to an older install]] has the whole step. Without a people folder an admin can still connect a folder, and a Vault an admin adds from a Git address is kept in Hatchdoor's state folder.

Two Vaults cannot share notes, so a folder that is already a Vault, sits inside one, or contains one is refused with `409 vault_path_overlap`. The message names the Vault in the way and how the folders relate, such as `This folder is inside the disabled Vault "Archive"`. A disabled Vault still keeps its folder. A Vault also cannot overlap Hatchdoor's own data folders: the one holding `vaults.json` (`/data/state` in the container), the cache folder, or the folder of the settings file. Hatchdoor refuses such a Vault with `400 invalid_vault_definition`, whether you are creating, editing or resuming it. The people folder and a home folder itself are refused too, with `400 vault_folder_is_a_home`: the Vaults go inside a home folder.

> [!note]
> A public demo instance (`HATCHDOOR_DEMO_MODE=true`) has no Settings screen, so it has no **Add a Vault** either.

## Where each Vault shows up

**Settings** lists your own Vaults and the ones shared with you, running or paused. An admin finds all others there too, behind **Show more you can't read** ([[How to share a Vault#Vaults an admin cannot read]]). The rest of the app (the sidebar, search, the graph) shows only running Vaults. A paused Vault disappears from browsing and search but keeps its entry, its files and its history. If a Vault you know exists is missing from the sidebar, check in Settings whether it is paused before assuming something is wrong.

Select a Vault in that list to open its own page, where its owner and the admins change its name, ignored files, archive folder, commit identity and Git settings. **Save Vault** can be pressed once a field differs from what is saved. If you leave the page with unsaved changes, Hatchdoor asks whether to save them, leave without saving or stay. It asks when you open another section of Settings or another Vault too. It does not ask when you reload or close the tab, and those changes are then lost.

## Pause and resume a Vault

This and disconnecting are for the Vault's owner and the admins. Open the Vault from the list in Settings and use **Pause Vault** or **Resume Vault** on its page. Pausing:

- Removes the Vault from the sidebar, search and the graph straight away.
- Leaves every file, the search index and any Git history as they were. Nothing is deleted or rebuilt.
- Stops all changes to that Vault, from agents too, until you resume it.

Pausing asks for no confirmation, because one click undoes it. A Vault paused while it indexes keeps the work done so far and carries on from there when you resume it.

## Disconnect a Vault

**Disconnect Vault**, on the same page, takes the Vault away for everyone, you included. Its files, its folder and its Git history stay on disk where they were. Only an admin can bring it back, so ask one if you did not mean it.

## Bring a removed Vault back, or delete its files

Once a Vault was removed, **Settings** shows an admin **Removed Vaults** under the list of Vaults, with whose each one was, when it was removed and where its folder is.

- **Bring back** puts the Vault on the list again with its settings, its notes and its owner. Whoever it was shared with stays out until it is shared again. If its owner was removed meanwhile, it comes back without one. It is refused while another Vault has its name or its folder.
- **Delete files** deletes the Vault's folder and everything in it, after a code from your phone. Nobody can bring the Vault back after that. An agent cannot do it. If the Vault's Git address was changed before, the clone it had until then stays in the state folder, under `vaults/<Vault ID>/retired-checkouts/`.
- **Take off the list** is there instead when the folder is already gone from the server. Hatchdoor then forgets the Vault's settings. If the folder is on a disk that is not connected, connect that first.

Hatchdoor refuses to delete a folder that holds another Vault or is inside one, and one that is only part of a larger Git repository, because more than this Vault would go.

A Vault removed before version 3.0 is not in the list. Connect its folder again with **Add a Vault**.

## Give a Vault to somebody else

For admins. **Give to someone else** on the Vault's page makes another person its owner and moves its folder into their home folder.

> [!warning]
> Obsidian, Syncthing or anything else that uses the folder where it is now will not find it any more. Point it at the new place afterwards.

- The new owner has to have joined, and the server needs a people folder.
- Everyone the Vault is shared with keeps it. The old owner loses it, unless a group still lets them in or the new owner shares it back.
- The Vault is away while the folder moves. On the same disk that is a moment. Between two disks, or two folders shared with the container by lines of their own such as `/data/vault` and `/data/people`, Hatchdoor copies everything, compares the copy and only then removes the original. That takes longer, and room for a second copy.
- If the move fails, the Vault stays where it was, with the owner it had. If the server stops in the middle, Hatchdoor puts things right when it starts again.
- If Hatchdoor could copy the folder but not remove all of the old one, the page names what is left. It tries again at its next start, unless the old folder is one it cannot rename, such as the whole folder that holds your Vaults (`HOST_VAULT_PATH`). Then delete what is left yourself.

It is refused when the new owner's home folder already has a folder with that name, when the folder holds another Vault or is inside one, and when the Vault is one part of a larger Git repository that Hatchdoor did not download itself.

## Ask an agent to do it

An agent manages Vaults with MCP tools, and needs **Let assistants change notes** turned on for anything but looking. See [[MCP tools reference#Vault collection: discovery and management]] for every parameter. You can ask in plain words, for example "pause my Work Vault in Hatchdoor". The agent then follows this pattern:

```text
1. Call list_vaults. Read the target Vault's vault_id and the current registry_revision.
2. Call enable_vault / disable_vault / disconnect_vault with that vault_id and expected_registry_revision.
3. If the registry_revision is out of date, the call is refused rather than racing another change. Re-read list_vaults and retry.
```

Creating a Vault works the same way, with `create_vault`: from a folder, from a Git address, or as a new empty one. An agent uses the shared MCP password in this version, so the first admin owns what it adds, and a new or downloaded Vault goes into that admin's home folder. [[How to deploy Hatchdoor with an agent]] shows an agent setting up Hatchdoor and its first Vault from scratch. An agent can add or move a Vault only to a folder inside the shared folder (`VAULT_PATH`, `/data/vault` in the stock install). A folder anywhere else is refused with `vault_path_outside_mount`: add that one from **Settings** yourself, and the agent can manage it from then on.

> [!tip]
> `list_vaults` always works, with or without write access, so an agent can look at every Vault, its status and what it allows before deciding anything needs to change. Every tool that changes a Vault or asks it to do something needs write access: `create_vault`, `edit_vault`, `enable_vault`, `disable_vault`, `disconnect_vault`, `sync_vault`, `retry_vault`, `refresh_vault` and `publish_recovery_branch`.

---

Related: [[Connect your first Vault]] · [[How to share a Vault]] · [[How to set up a Git-backed Vault]] · [[How to deploy Hatchdoor with an agent]] · [[MCP tools reference]] · [[HTTP API reference]] · [[Vault lifecycle states]]
