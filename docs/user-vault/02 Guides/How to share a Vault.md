---
tags: [type/how-to, topic/people, topic/vaults]
---

# How to share a Vault

Every Vault has one **owner**, and nobody else can read it until it is shared with them. Sharing is per person: each one gets **Read** or **Read and write**. Somebody who has no access to a Vault does not find it anywhere in Hatchdoor, not even its name.

The owner is the admin who connected the folder. A Vault that an agent connects belongs to the first admin, and so does every Vault that was there before anyone could sign in.

> [!warning] Agents do not follow this yet
> In this version, agents use the shared MCP password, and it still opens every Vault, whoever they work for. Give that password only to people who may read everything. See [[The security model#MCP bearer token]].

## Share a Vault with someone

They need to be on the server first: [[How to add people and choose admins#Add a person]].

1. Open **Settings**, select the Vault, and select **Share**.
2. Choose the person and what they can do, **Read** or **Read and write**, and select **Share**.

They have the Vault from their next click, without signing in again. Someone who has not used their invite link yet can already be in the list, and finds the Vault when they join.

The same window lists everyone who has access, the owner first. Change the choice next to a name to change what that person can do. **Stop** takes them out: from their next click on, the Vault is gone for them.

## Who can do what

| | Read | Read and write | Owner | Admin without access |
| --- | --- | --- | --- | --- |
| Read, search and browse its notes, see the graph, download attachments | Yes | Yes | Yes | No |
| Change notes, attachments and tags | No | Yes | Yes | No |
| **Sync now** or **Commit now**, **Rebuild search index**, **Try again** | No | Yes | Yes | No |
| Share it, rename it, change its settings, publish a recovery branch, pause it, disconnect it | No | No | Yes | Yes |
| See who else has access | Yes | Yes | Yes | Yes |
| Leave it | Yes | Yes | No | |

A Vault that takes no changes at all, such as one in **Pull only** or in a folder Hatchdoor may not write to, stays that way for everyone.

Some things are for admins alone: connecting a folder, pointing a Vault at another folder on the server, and everything under **This server** in Settings except the list of people.

The owner is always in the list and cannot be taken out of it.

## Vaults an admin cannot read

An admin looks after every Vault and does not read every Vault. Search, the sidebar and the graph show an admin only their own Vaults and the ones shared with them. In Settings the others are behind **Show 3 more you can't read**, under the list. On such a Vault's page an admin can rename it, pause it, disconnect it and share it.

To read one, select **Give yourself access** on its page and choose **Read** or **Read and write**. From then on you are in its list of who has access, where the owner sees you. The [[The security model#What is on disk|activity record]] says that you did it yourself. To undo it, use **Stop** next to your own name.

An admin of the server also controls the computer it runs on, or knows who does. Whoever can open the folders there can read the notes without Hatchdoor. Sharing decides what people see in Hatchdoor and does not encrypt anything.

## Leave a Vault

Open a Vault under **Shared with you** in Settings and select **Leave this Vault**. You lose it at once. The owner or an admin can share it with you again. An admin takes themselves out with **Stop** in the **Share** window instead.

## When someone is removed

Everything shared with them ends. The Vaults they owned stay where they are, with no owner, and the people they were shared with keep their access. The admins look after such a Vault: it is behind **Show more you can't read**, and says that its owner was removed. Before you remove somebody, Hatchdoor lists the Vaults that lose their owner.

---

Related: [[How to add people and choose admins]] · [[How to manage multiple Vaults]] · [[The security model]] · [[HTTP API reference#Who can open a Vault]]
