---
tags: [type/how-to, topic/people]
---

# How to get back in when you are locked out

You forgot your password, lost the phone with your codes, or both. Hatchdoor has no email to send and cannot show you either of them again, so somebody has to let you back in. Your notes are plain files on the server and are not affected.

| What happened | An admin can help | Nobody else is an admin |
| --- | --- | --- |
| You forgot your password | [[#You forgot your password\|A reset link]] | [[#There is no admin to ask\|The command on the server]] |
| You lost the phone, or it was stolen | [[#You lost your phone\|They remove your code]] | [[#There is no admin to ask\|The command on the server]] |
| You only sign in through a service, and it is down | [[#You only sign in through a service, and it is down\|A reset link]] | [[#There is no admin to ask\|The command on the server]] |
| You forgot the password and lost the phone | [[#You lost both\|They remove your code and make a reset link]] | [[#There is no admin to ask\|The command on the server]] |
| "Nobody can sign in right now" | Nobody can | [[#A damaged file stops everyone\|A backup]] |

If you have both and the sign-in page refuses them, [[How to troubleshoot common problems#You cannot sign in]] says what each message means. "Too many wrong tries" is no lock: wait until the button counts down and try again. [[How to troubleshoot common problems#Too many wrong tries]] says what to do when it keeps coming back. If you still have the phone and only bought a new one, you are not locked out: [[Browse and review through the Web UI#Manage your own sign-in|move your codes]] yourself.

## You forgot your password

Ask an admin of your Hatchdoor for a **reset link**. The admin does this:

1. Open **Settings** → **People and groups** and select the person.
2. Under **Ways in**, select **Make a reset link**, then **Make the link**. Hatchdoor may ask for the code from the admin's own phone first.
3. Copy the link and send it to the person yourself. Hatchdoor shows it this one time and sends nothing.

Whoever gets the link opens it, types the six digits their authenticator app shows, and then chooses a new password within 15 minutes. That signs them in and signs all their other devices out.

The link works once, for 24 hours. The old password keeps working until the link is used, so somebody who remembers it after all can just sign in. While the link waits, the person's page says so and has **Cancel the link**. Making another one ends the one before.

An admin cannot make a reset link for themselves. Another admin can, and otherwise there is [[#There is no admin to ask|the command on the server]].

If you connected an account at [[How to connect a sign-in service|a sign-in service]], such as Pocket ID, you need nobody's help: sign in with that. Afterwards you can [[How to connect a sign-in service#Live without a password|replace the password]] yourself: remove the old one and choose another. Hatchdoor first asks for the code from your phone. If you have no authenticator app it asks for that password instead, and the link under the field lets you sign in at the service once more in its place.

## You lost your phone

First try the authenticator app's own backup: many of them can restore your codes on a new phone. If the phone was stolen, that is not enough, because whoever has it has your codes too. Once you are in, use **New phone** on your own page, which makes the old codes worthless, or have an admin remove your code.

Without such a backup, ask an admin to remove your code. The admin opens the person's page in **People and groups** and selects **Remove** next to **Authenticator code**. The person is signed out everywhere at once, the lost phone included. At their next sign-in they type their password as usual and add a code from the new phone. Where an admin [[How to add people and choose admins#Let people do without a code|lets people do without one]], somebody with a password of 15 characters or more is asked for none.

> [!warning] Remove a code only when the person is ready to sign in
> From that moment until they add the new phone, their password alone lets somebody in, and whoever comes first adds their own phone. So agree on a moment, remove the code, and have them sign in right away. If somebody else may know the password, make a reset link as well.

## You lost both

An admin first [[#You lost your phone|removes the code]] and then [[#You forgot your password|makes a reset link]]. That link asks for no code, since there is none. It lets the person choose a password and add their new phone. Whoever opens it gets in, so send it only to them, in a way you trust.

## You only sign in through a service, and it is down

If you have no password and [[How to connect a sign-in service|your sign-in service]], such as Pocket ID, does not answer, ask an admin for a **reset link**, as in [[#You forgot your password]]. It gives you a password, and has you add a code from your phone if you need one and have none.

Your account at the service stays connected, so you can use it again as soon as the service is back. Then keep the password for the next time, or [[How to connect a sign-in service#Live without a password|remove it]].

## There is no admin to ask

Whoever can run commands on the server can make a reset link for anyone, admin or not. In the folder with your `compose.yaml`, while Hatchdoor is running, with your own sign-in name in place of `lotte`:

```bash
docker compose exec hatchdoor /app/hatchdoor --reset-link lotte
```

It prints a link. Open it in your browser, choose a new password and add a code from your phone. It asks for neither the old password nor the old code, so treat the link as a key until you have used it. If you open Hatchdoor at another address, put that address in place of the part before `/reset`.

The command only prints. Your old password and phone keep working until the link is used, nobody is signed in or out before that, and nobody becomes an admin by it. The link works once, for 24 hours, and ends a reset link made for the same person before. Using it signs all your other devices out, and the [[The security model#What is on disk|activity record]] says that the reset came from the server.

If it answers that nobody signs in with that name, check the spelling. Capital letters do not matter. The names are in `data/state/people.json`, which only Hatchdoor's own user and `root` can read:

```bash
sudo grep '"sign_in_name"' data/state/people.json
```

That list also has people who were removed, and they cannot be let back in this way. An admin adds them as a new person, under another name, because a name that somebody had is never given out again.

### The only admin is gone for good

When the only admin left, or cannot be reached any more, somebody who runs the server takes over:

1. Run the command with the sign-in name of that admin, open the link, and choose a password and add your own phone. You are now signed in as them.
2. In **Settings** → **People and groups**, add yourself if you are not there yet, and make yourself an admin. You have to have joined first.
3. Sign out, sign in as yourself, and remove the old admin. Their Vaults stay where they are, without an owner, and you can [[How to manage multiple Vaults#Give a Vault to somebody else|give each one an owner]], yourself included.

## "This reset link no longer works"

It was used already, is more than 24 hours old, an admin cancelled it or made a newer one, or you became an admin since it was made. The page does not say which. Ask for a new one. If you never used the link and remember your old password after all, that password still works.

## You did not ask for this

After somebody used a reset link for you, or an admin removed your code, Hatchdoor says so in **Since you were last here** at your next visit, with who made the link. Select **That wasn't me** if you know nothing about it, and follow the steps.

If your codes were moved to a phone that is not yours, those steps can ask for a code you no longer have. Then have an admin remove your code and make you a reset link, or use [[#There is no admin to ask|the command on the server]].

## A damaged file stops everyone

"Nobody can sign in right now" means that Hatchdoor cannot read the files that say who can sign in. No reset link helps, and the command makes none: it names the file instead, and the copies Hatchdoor saved in `data/state/saved-copies` before an update. A copy from 2.x has no people in it and does not help here. Stop Hatchdoor, put that file back from a backup of the state folder (`data/state`), and start it again.

> [!warning] An older copy brings back that day's passwords
> `people.json` from a backup undoes, for everyone, what changed since: people added, renamed or removed, who is in which group, new passwords and new phones. Somebody you removed since then can sign in again, and so can somebody who knows a password that was changed because of it. Look through **People and groups** right after, and use the newest copy you have.

If the whole state folder is gone, Hatchdoor starts as a fresh install, with a [[Install Hatchdoor with Docker Compose#Open the setup link|setup link]] and an empty Vault list. The notes in your Vault folders and in the home folders are still there, and an admin adds those folders again. A Git Vault that Hatchdoor downloaded before version 3.0, or on a server without a people folder, was in the state folder, so changes it had not pushed yet are lost with it.
