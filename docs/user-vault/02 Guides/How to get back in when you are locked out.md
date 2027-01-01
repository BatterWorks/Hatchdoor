---
tags: [type/how-to, topic/people]
---

# How to get back in when you are locked out

You forgot your password, lost the phone with your codes, or both. Hatchdoor has no email to send and cannot show you either of them again, so somebody has to let you back in. Your notes are plain files on the server and are not affected.

| What happened | An admin can help | Nobody else is an admin |
| --- | --- | --- |
| You forgot your password | [[#You forgot your password\|A reset link]] | [[#There is no admin to ask\|The command on the server]] |
| You lost the phone, or it was stolen | [[#You lost your phone\|They remove your code]] | [[#There is no admin to ask\|The command on the server]] |
| You only sign in through a service, and it is down or set up wrong | [[#You only sign in through a service, and it is down\|A reset link]] | [[#There is no admin to ask\|The command on the server]] |
| You forgot the password and lost the phone | [[#You lost both\|They remove your code and make a reset link]] | [[#There is no admin to ask\|The command on the server]] |
| The wrong person became the admin | Nobody can | [[#The wrong person became the admin\|The command on the server]] |
| "Nobody can sign in right now" | Nobody can | [[#A damaged file stops everyone\|A backup]] |
| The state folder is gone | Nobody can | [[#The state folder is gone\|A new setup link]] |
| "Hatchdoor won't sign you in here" | [[#Hatchdoor refuses your address\|Another address]] | [[#Hatchdoor refuses your address\|Another address, or a line in `.env`]] |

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

If you also have a Hatchdoor password, use that. The sign-in page has a password box, and when Hatchdoor goes straight to the service, the box is at `/sign-in` behind the address of your Hatchdoor.

If you have no password and [[How to connect a sign-in service|your sign-in service]], such as Pocket ID, does not answer or its settings in Hatchdoor are wrong, ask an admin for a **reset link**, as in [[#You forgot your password]]. It gives you a password, and has you add a code from your phone if you need one and have none.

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
2. In **Settings** → **People and groups**, add yourself if you are not there yet, and open your invite link in a private window, so that you stay signed in here. Once you have joined, make yourself an admin.
3. Sign out, sign in as yourself, and remove the old admin. Their agent keys stop with that, [[How to upgrade Hatchdoor#Give each agent its own key|the shared token from 2.x]] included when it is theirs, so first make new keys for the agents you still use. Their Vaults stay where they are, without an owner, and an admin can go on sharing them. [[How to manage multiple Vaults#Give a Vault to somebody else|Giving one an owner]] moves its folder, so read that first.

### The wrong person became the admin

Right after the setup or an update to 3.0, somebody else in the house may have gone first. They own every Vault then. Talk to them: they can add you and make you an admin.

If they will not, take over their account. It keeps the Vaults where they are and your agents working:

1. [[#There is no admin to ask|Run the command]] with their sign-in name, open the link, and choose a password and add your own phone. That signs them out everywhere.
2. Go to **Settings** → **Your sign-in and agent keys** right away. If they connected an account at a sign-in service, remove it, because they can still come back in with it. Cancel the agent keys you do not know. Keep **Shared token from 2.x** while your agents use it.
3. In **Settings** → **People and groups**, open that account and select **Rename**. Give it a sign-in name of your own that nobody here has.
4. In **People and groups**, look at who else is there. Take the admin role from, or remove, everybody you did not expect.
5. Add the other person again if they should have an account. They need another name, because the one they had is not given out again.

## "This reset link no longer works"

It was used already, is more than 24 hours old, an admin cancelled it or made a newer one, or you became an admin since it was made. The page does not say which. Ask for a new one. If you never used the link and remember your old password after all, that password still works.

## You did not ask for this

After somebody used a reset link for you, or an admin removed your code, Hatchdoor says so in **Since you were last here** at your next visit, with who made the link. Select **That wasn't me** if you know nothing about it, and follow the steps.

If your codes were moved to a phone that is not yours, those steps can ask for a code you no longer have. Then have an admin remove your code and make you a reset link, or use [[#There is no admin to ask|the command on the server]].

## A damaged file stops everyone

"Nobody can sign in right now" means that Hatchdoor cannot read the files that say who can sign in. No reset link helps, and the command makes none: it names the file instead, and the copies Hatchdoor saved in `data/state/saved-copies` before an update. The log of Hatchdoor names them too.

1. Stop Hatchdoor with `docker compose stop`.
2. Put that one file back in the state folder (`data/state`, or your `HOST_STATE_PATH`), from your newest backup of the state folder. A saved copy of a 3.x version works too. One of 2.x has no people in it and does not help here.
3. Give the file to Hatchdoor's user, here for `people.json`:

   ```bash
   sudo chown 65532:65532 data/state/people.json
   ```

4. Start Hatchdoor with `docker compose up -d`.

If the log says that a file has a format this Hatchdoor does not read, nothing is damaged. You went back to an older version, and [[How to upgrade Hatchdoor#Go back to an earlier 3.x version]] has the step that is missing.

If you have no backup and no saved copy from 3.x, the people cannot be saved, and your notes can. Deleting the damaged file does not help. Stop Hatchdoor, set the whole folder aside with `sudo mv -T data/state data/state-before` (if it says "Directory not empty", use another name), and follow [[Understand where your data lives#If you lose the state folder]]. If `data/state-before` has a `vaults` folder, keep it: it has the notes of Vaults that Hatchdoor downloaded from Git.

> [!warning] An older copy brings back that day's passwords and agent keys
> `people.json` from a backup undoes, for everyone, what changed since: people added, renamed or removed, who is in which group, new passwords and new phones. Somebody you removed since then can sign in again, and so can somebody who knows a password that was changed because of it. `agent-keys.json` does the same for agents: a key you cancelled works again. Use the newest copy you have, and go through the list in [[Understand where your data lives#Put a backup back]] right after.

## The state folder is gone

If you have a backup of it, [[Understand where your data lives#Put a backup back|put that back]].

Without one, Hatchdoor becomes a fresh install with a setup link, no people and an empty Vault list. Your notes folders and the home folders are still there. [[Understand where your data lives#If you lose the state folder]] has the commands it needs before it starts again, and says which notes can be lost.

## Hatchdoor refuses your address

"Hatchdoor won't sign you in here" means that the address you used is not encrypted. You came over plain HTTP from outside the home network, or **HTTPS only** is on. Use the address that starts with `https://`.

If that one does not work either, the program that adds the HTTPS may be broken. Whoever runs the server then lets plain HTTP in from home again:

1. Put `HATCHDOOR_HTTPS_ONLY=false` in `.env`. If there is such a line already, change that one. It wins over what an admin chose in Settings.
2. Run `docker compose up -d`.
3. At home, open Hatchdoor at the number of the server and its port, such as `http://192.168.1.20:42824`. A browser that used the `https://` name before keeps changing that name to HTTPS for up to a year. If nothing answers, Hatchdoor only listens to its own computer: open `http://localhost:42824` there, or [[Install Hatchdoor with Docker Compose#Optional: expose Hatchdoor to your LAN|let the home network in]]. If you took the `ports` section out of `compose.yaml`, put it back for now.
4. Once HTTPS works, put the line in `.env` back as it was, or take it out if it was not there. Do the same with the `ports` section, and run `docker compose up -d` again.

Installed without a container, Hatchdoor also [[The security model#HTTPS|lets in a browser on the server itself]]. [[How to troubleshoot common problems#Hatchdoor won't sign you in here]] has the other causes.
