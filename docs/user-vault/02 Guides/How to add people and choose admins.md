---
tags: [type/how-to, topic/people]
---

# How to add people and choose admins

Each person who uses your Hatchdoor signs in as themselves, with a name, a password and codes from their own phone. An **admin** adds them, renames them, helps them back in, removes them and decides who else is an admin. The person who [[Install Hatchdoor with Docker Compose#Open the setup link|set Hatchdoor up]] is the first one.

All of this is in **Settings** → **People and groups**. Only people work there in this version. Groups come later.

Someone you add can open no Vault until one is shared with them. [[How to share a Vault]] says how, and who can do what with it. Only admins see this server's settings.

## Add a person

1. Open **Settings** → **People and groups** and select **Add a person**.
2. Type a sign-in name for them, such as `lotte`, and select **Add and make a link**. No email address is needed.
3. Copy the **invite link** and send it to them yourself, in a message for instance. Hatchdoor shows it this one time and sends nothing.

They open the link, choose a password and add a code to the authenticator app on their phone. Then they are in. You never see their password.

The link works once, for 7 days. Only finishing uses it up, so opening it to have a look does no harm. If somebody else is signed in to that browser, Hatchdoor says so and asks before it signs them out.

Until they join, their page under **People and groups** says how long the link still works. If the link got lost or ran out, open that page and select **Make a new link**. The one before it stops working.

> [!note] The link starts with the wrong address?
> It starts with the **Public address** from [[Settings and environment variables reference|the settings]] when you set one, and otherwise with the address in your own browser. If that address only works on your computer, such as `http://localhost:42824`, put one in its place that also works on theirs. The rest of the link stays as it is.

## "This invite no longer works"

The link was used already, is more than 7 days old, or an admin made a newer one or cancelled it by removing the person. The page does not say which, because whoever holds a dead link need not know. Someone who already chose their password with it can just sign in. Otherwise, make them a new link.

## Make someone an admin, or take that away

Open the person's page and use the switch next to **Admin**. An admin can add, rename and remove people, make other people admins, and take the role from anyone, you included. They also change this server's settings, connect folders, and share or disconnect every Vault. Being an admin does not let them read a Vault, but [[How to share a Vault#Vaults an admin cannot read|they can give themselves access]], and the owner sees that. All admins are equal, and the first one has nothing extra. Hatchdoor asks for the code from your phone first, and then not again for 15 minutes.

You can give up the role yourself the same way. You keep your own Vaults and everything shared with you. The only admin cannot, and cannot be removed either, because then nobody could manage the server. Make someone else an admin first.

Someone who has not joined yet cannot be an admin.

What an admin did stays after they lose the role or are removed, and so does an invite link or a reset link of theirs that nobody used yet. The list shows who has one waiting. Cancel a reset link on that person's page, and make a new invite link to end the old one.

## Rename someone

Select **Rename** on the person's page. They sign in with the new name from now on, and their password and codes stay the same. Lines that Hatchdoor already wrote in its [[The security model#What is on disk|activity record]] keep the old name.

A sign-in name that somebody had is never given to anyone else, also not in other capitals. That way an old line about `lotte` can only mean one person. They can take their own old name back.

## Help someone back in

Under **Ways in** on a person's page, **Make a reset link** is for a forgotten password, and **Remove** next to **Authenticator code** is for a lost phone. Both ask for the code from your phone first. Neither is there on your own page. [[How to get back in when you are locked out]] says what each one does, and when to use which.

## Remove someone

Select **Remove** at the bottom of the person's page. They are signed out everywhere at their next request, and their password and codes are gone. No note is deleted. Everything shared with them ends, and [[How to share a Vault#When someone is removed|the Vaults they owned]] go to the care of the admins. Hatchdoor lists those Vaults before you confirm. Their name stays on file, so nobody else gets it.

If they never joined, their invite link stops working and the name is free again. Removing an admin asks for the code from your phone.

## What everyone else sees

Someone who is not an admin sees in Settings their own Vaults, the Vaults shared with them, their own sign-in, and **People and groups**. There they see who is on the server and who is an admin, without any buttons. The server's settings and the banner about a new release are for admins. The **Layout** settings reach only admins' browsers for now, so everyone else sees both sidebar lists and the default note width. Hatchdoor refuses these changes from them on its [[HTTP API reference#People|HTTP API]] too.
