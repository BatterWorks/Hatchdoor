---
tags: [type/how-to, topic/people]
---

# How to add people and choose admins

Each person who uses your Hatchdoor signs in as themselves, with a name, a password and codes from their own phone. An **admin** adds them, renames them, helps them back in, removes them and decides who else is an admin. The person who [[Install Hatchdoor with Docker Compose#Open the setup link|set Hatchdoor up]] is the first one.

All of this is in **Settings** → **People and groups**. The same page holds the [[#Put people in groups|groups]], which let you share a Vault with several people in one go.

Someone you add can open no Vault until one is shared with them or they add one of their own. [[How to share a Vault]] says how sharing works, and who can do what with a Vault. Only admins see this server's settings.

## Add a person

1. Open **Settings** → **People and groups** and select **Add a person**.
2. Type a sign-in name for them, such as `lotte`. If you have groups, pick the ones they belong in: they get every Vault those groups open.
3. Select **Add and make a link**. No email address is needed.
4. Copy the **invite link** and send it to them yourself, in a message for instance. Hatchdoor shows it this one time and sends nothing.

Hatchdoor also makes their **home folder**, named after that sign-in name, where [[How to manage multiple Vaults#Add another Vault|the Vaults they add themselves]] are kept.

They open the link, choose a password and add a code to the authenticator app on their phone. Then they are in. You never see their password. If a sign-in service is connected, they can [[How to connect a sign-in service#Choose the service on a setup or invite link|pick that on the link]] in place of a password.

The link works once, for 7 days. Only finishing uses it up, so opening it to have a look does no harm. If somebody else is signed in to that browser, Hatchdoor says so and asks before it signs them out.

Until they join, their page under **People and groups** says how long the link still works. If the link got lost or ran out, open that page and select **Make a new link**. The one before it stops working.

> [!note] The link starts with the wrong address?
> It starts with the **Public address** from [[Settings and environment variables reference|the settings]] when you set one, and otherwise with the address in your own browser. If that address only works on your computer, such as `http://localhost:42824`, put one in its place that also works on theirs. The rest of the link stays as it is.

## "This invite no longer works"

The link was used already, is more than 7 days old, or an admin made a newer one or cancelled it by removing the person. The page does not say which, because whoever holds a dead link need not know. Someone who already chose their password with it can just sign in. Otherwise, make them a new link.

## Make someone an admin, or take that away

Open the person's page and use the switch next to **Admin**. An admin can add, rename and remove people, make other people admins, and take the role from anyone, you included. They also change this server's settings, connect folders, share or disconnect every Vault, bring removed ones back, delete their files and give a Vault to somebody else. Being an admin does not let them read a Vault, but [[How to share a Vault#Vaults an admin cannot read|they can give themselves access]], and the owner sees that. All admins are equal, and the first one has nothing extra. Hatchdoor asks for the code from your phone first, and then not again for 15 minutes.

You can give up the role yourself the same way. You keep your own Vaults and everything shared with you. The only admin who can sign in cannot, and cannot be removed either, because then nobody could manage the server. Make someone else an admin first.

Someone who has not joined yet cannot be an admin. Somebody who [[#Let people do without a code|signs in without a code]] is signed out when you make them one, and adds a code when they sign in again.

What an admin did stays after they lose the role or are removed, and so does an invite link or a reset link of theirs that nobody used yet. The list shows who has one waiting. Cancel a reset link on that person's page, and make a new invite link to end the old one.

## Put people in groups

A **group** is a list of people with a name, such as *Household*. [[How to share a Vault#Share with a group|Share a Vault with it]], and everyone in it can open that Vault. Put somebody new in the group later, and they get all its Vaults at once.

- **Add one** with **Add a group** on **People and groups**. Give it a name no other group has, and pick who is in it. It can start empty.
- **Put someone in or take them out** on the group's page, or with the buttons under **Groups** on the person's page. It counts from their next click. When you take somebody out, Hatchdoor says which Vaults they lose by it, and **Undo** puts them back.
- **Rename it** with **Rename** on its page. Its people and its Vaults stay.
- **Remove it** with **Remove group**. Hatchdoor first lists who loses which Vault, and who can only read one from then on. Nobody gets a share of their own in its place, and no person and no note is deleted.

Only admins do this. A group holds people and no other groups, and being in one never makes anybody an admin. Nobody can leave a group by themselves, so ask an admin.

## Rename someone

Select **Rename** on the person's page. They sign in with the new name from now on, and their password and codes stay the same. Lines that Hatchdoor already wrote in its [[The security model#What is on disk|activity record]] keep the old name.

A sign-in name that somebody had is never given to anyone else, also not in other capitals. That way an old line about `lotte` can only mean one person. They can take their own old name back. Their home folder keeps the name it was made with.

## Help someone back in

Under **Ways in** on a person's page, **Make a reset link** is for a forgotten password, and **Remove** next to **Authenticator code** is for a lost phone. Both ask for the code from your phone first. Neither is there on your own page. [[How to get back in when you are locked out]] says what each one does, and when to use which. An unused reset link stops working when its person becomes an admin, because an agent may have made it.

## Sign someone out

**Sign out everywhere**, on a person's page, is for a lost phone or laptop. They sign in again on every device. You do not see which devices they have: only they do, on their own page. Their agent keys keep working.

If you think somebody got in who shouldn't have, **Sign everyone out** does it for every person at once, except you on this device. It is in **Settings** → **Security** → **What was tried**, which also shows whose names were tried and what changed about who can get in. Both ask for the code from your phone.

## Let people do without a code

Everyone needs a code from their phone, unless you turn that off in **Settings** → **Security** → **Signing in**. People who are not admins then choose for themselves. Without a code their password needs at least 15 characters. An invite asks a new person for such a password, with a tick for whoever wants a code anyway. Somebody who has a code can select **Stop using it** on their own page. Admins always need one.

A guessed or reused password is then enough to get in as that person, so leave it on when Hatchdoor can be reached from the internet. [[The security model#The code from your phone]] has the details.

## Let people sign in with an account they already have

If you run a sign-in service such as Pocket ID or Authelia, people can use their account there in place of the password: [[How to connect a sign-in service]]. You still add each of them here first, and each connects their own account. A person's page then says so, as in *Signs in with a password, an authenticator code and Pocket ID (nora)*.

**Remove** next to that account, on the person's page, takes it off and signs out the browsers where they came in with it: [[How to connect a sign-in service#Take somebody's account off]].

## Look after agent keys

Everyone makes keys for their own agents ([[Connect your agent]]). **Settings** → **Agent access (MCP)** lists all of them, sorted by person, and so does **Agent keys** on each person's page. **Cancel** stops a key at once. You see what a key may do, never the key itself.

A key marked **admin key** does an admin's work on this server. Only an admin can make one, for an agent of their own, and it has an end date a year away at most. Taking the admin role from somebody stops their admin keys at once, and Hatchdoor names them before you confirm. Their other keys keep working. An agent with an admin key can do most of what this page describes. It also makes, changes and cancels the other keys of the admin it works for, so you can ask one agent to make keys for the rest, and Hatchdoor tells you about each at your next visit. It cannot touch an admin key, the sign-in of an admin or the keys of another admin: [[The security model#Agent keys]].

**Make a key for** a person, on their page, is for someone who would rather not do it themselves. The agent works as that person, never as you. You see the key once and pass it on, and Hatchdoor tells them about it at their next visit.

Two switches on **Agent access (MCP)** count for every key on the server, and both ask for the code from your phone. **Let assistants connect (MCP)** off means no key works. **Let assistants change notes** off means every key only reads. No key is deleted or changed, so turning them on again gives everyone back what they had.

## Remove someone

Select **Remove** at the bottom of the person's page. They are signed out everywhere at their next request, their agent keys stop at once, and their password, their codes and the account they connected at [[How to connect a sign-in service|a sign-in service]] are gone. It does not work the other way around: somebody removed at that service is still a person here. No note is deleted. Everything shared with them ends, they leave every group, and [[How to share a Vault#When someone is removed|the Vaults they owned]] go to the care of the admins. Hatchdoor lists those Vaults before you confirm. Their home folder stays on disk. Their name stays on file, so nobody else gets it, nor the folder.

If they never joined, their invite link stops working and the name is free again. Whoever gets it next gets the home folder of that name too. Removing an admin asks for the code from your phone. Hatchdoor also warns you when the person is the one whom visitors of a [[The security model#A public demo|public demo]] look around as.

## What everyone else sees

Someone who is not an admin sees in Settings their own Vaults with **Add a Vault**, the Vaults shared with them, their own sign-in, and **People and groups**. There they see who is on the server, who is an admin, every group and who is in it, but cannot change any of it. A person's page and a group's page show them only the Vaults they can open themselves. **Who can open what** shows them [[How to share a Vault#See who can open what|the same table]] for those Vaults. The server's settings and the banner about a new release are for admins. The **Layout** settings reach only admins' browsers for now, so everyone else sees both sidebar lists and the default note width. Hatchdoor refuses these changes from them on its [[HTTP API reference#People|HTTP API]] too.
