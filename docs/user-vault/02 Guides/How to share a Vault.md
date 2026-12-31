---
tags: [type/how-to, topic/people, topic/vaults]
---

# How to share a Vault

Every Vault has one **owner**, and nobody else can read it until it is shared with them. You share it with a person or with a whole group, to **Read** or to **Read and write**. Somebody who has no access to a Vault does not find it anywhere in Hatchdoor, not even its name.

The owner is whoever added it. Every Vault that was there before anyone could sign in belongs to the first admin.

An agent follows its person. It reaches a Vault only while the person it works for does, and does no more there than they can. When somebody loses a Vault, their agents lose it at the next call. An agent with a key at **Manage** can share the Vaults its person owns, and one with an admin key any Vault. See [[Connect your agent#What a key may do]].

## Share a Vault with someone

They need to be on the server first: [[How to add people and choose admins#Add a person]].

1. Open **Settings**, select the Vault, and select **Share**.
2. Choose the person or the group and what they can do, **Read** or **Read and write**, and select **Share**.

They have the Vault from their next click, without signing in again. Someone who has not used their invite link yet can already be in the list, and finds the Vault when they join.

The same window lists everyone who has access, the owner first. Change the choice next to a name to change what that person can do. **Stop** takes them out: from their next click on, the Vault is gone for them.

## Share with a group

A **group** is a list of people that an admin keeps: [[How to add people and choose admins#Put people in groups]]. The groups come first in the list you choose from. You can share your Vault with any of them, also one you are not in and one nobody is in yet.

Everyone in the group can open the Vault for as long as they are in it. Somebody can get in more than one way, by themselves and through a group or two. Then the highest level counts, and the list says so next to their name: *Can read and write anyway, through Household*.

**Stop** next to a group first lists who loses the Vault by it and who can only read it from then on. Somebody who keeps the same level another way is not in that list.

## See who can open what

**Settings** → **People and groups** → **Who can open what** shows it all in one table. The groups and the people are down the side and the Vaults across the top. Each square says what that group or person can do with that Vault:

- **Read**, **Read and write** or **Owner**. A dot means no access.
- **via Household** in small letters under it means that they get this level through that group.

Press a square to change it. The choice counts at once. A card in the corner then names everyone who lost the Vault or can only read it now, and **Undo** puts it back. When a group lets the person in too, the lowest choice reads **Only through Household** in place of **No access**: it ends what they have of their own, and the group still lets them in. To keep them out, take them out of the group, or change the group's own square.

Press a Vault's name to open its **Share** window, and a person or a group to open their page.

An admin sees every Vault, with the ones they can't read in shaded columns. Everyone else sees the Vaults they can open, and can press only the squares of their own. On a phone the names stay in place while you move the Vaults sideways. The button is not there while you are alone on the server without a group.

## Who can do what

| | Read | Read and write | Owner | Admin without access |
| --- | --- | --- | --- | --- |
| Read, search and browse its notes, see the graph, download attachments | Yes | Yes | Yes | No |
| Change notes, attachments and tags | No | Yes | Yes | No |
| **Sync now** or **Commit now**, **Rebuild search index**, **Try again** | No | Yes | Yes | No |
| Share it, rename it, change its settings, publish a recovery branch, pause it, disconnect it | No | No | Yes | Yes |
| See who else has access | Yes | Yes | Yes | Yes |
| Bring it back once it is removed, delete its files, give it to somebody else | No | No | No | Yes |
| Leave it | Yes, unless only a group lets you in | Yes, unless only a group lets you in | No | |

A Vault that takes no changes at all, such as one in **Pull only** or in a folder Hatchdoor may not write to, stays that way for everyone.

Some things are for admins alone, whoever owns the Vault: connecting a folder that is already on the server, pointing a Vault at another one, [[How to manage multiple Vaults#Bring a removed Vault back, or delete its files|what happens to a removed Vault]], [[How to manage multiple Vaults#Give a Vault to somebody else|giving a Vault to somebody else]], and everything under **This server** in Settings except the list of people.

The owner is always in the list and cannot be taken out of it.

## Vaults an admin cannot read

An admin looks after every Vault and does not read every Vault. Search, the sidebar and the graph show an admin only their own Vaults and the ones shared with them. In Settings the others are behind **Show 3 more you can't read**, under the list. On such a Vault's page an admin can rename it, pause it, disconnect it, share it and give it to somebody else.

To read one, select **Give yourself access** on its page and choose **Read** or **Read and write**. From then on you are in its list of who has access, where the owner sees you. The [[The security model#What is on disk|activity record]] says that you did it yourself. To undo it, use **Stop** next to your own name.

An admin of the server also controls the computer it runs on, or knows who does. Whoever can open the folders there can read the notes without Hatchdoor. Sharing decides what people see in Hatchdoor and does not encrypt anything.

## Leave a Vault

Open a Vault under **Shared with you** in Settings and select **Leave this Vault**. You and your agents lose it at once, unless a group still lets you in. Hatchdoor tells you before you leave, and says which group. Only an admin can take you out of it, so the button is not there on a Vault you reach through a group alone. The owner or an admin can share it with you again. An admin takes themselves out with **Stop** in the **Share** window instead.

## When someone is removed

Everything shared with them ends. The Vaults they owned stay where they are, with no owner, and the people they were shared with keep their access. The admins look after such a Vault: it is behind **Show more you can't read**, and says that its owner was removed. **Give to someone else** on its page gives it a new owner. Before you remove somebody, Hatchdoor lists the Vaults that lose their owner.

---

Related: [[How to add people and choose admins]] · [[How to manage multiple Vaults]] · [[The security model]] · [[HTTP API reference#Who can open a Vault]]
