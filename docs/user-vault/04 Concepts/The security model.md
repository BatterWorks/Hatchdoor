---
tags: [type/explanation, topic/security]
---

# The security model

People sign in with a name, a password and a code from their phone, each agent uses a key that its person made for it, and each Git-backed Vault may hold a token Hatchdoor uses to reach its remote. Give an agent a key of its own, let it change notes only when you need that, and [[How to put Hatchdoor on the internet|put HTTPS in front of Hatchdoor]] before you reach it from the internet.

The rest of this page is the detail. Hatchdoor has three separate kinds of secret. Each protects a different boundary, and none stands in for another.

## The three secrets

| Secret | Protects | Where it is set |
| --- | --- | --- |
| **Your password**, with the code from your phone | The browser and the HTTP API: `/api/v1/vaults/...`, Settings, model setup | Chosen with the setup link of a fresh install, with an invite link or with a reset link |
| **Agent keys**, one for each agent | What an agent reaches over `/mcp`, for one person | Made by that person under **Your sign-in and agent keys**, or by an admin for them |
| **Git HTTPS credentials** | Hatchdoor's own outbound connection to a Git remote | Per-Vault, entered in Settings |

The first two decide who can reach Hatchdoor and what they can do. The third lets Hatchdoor prove who it is to a Git server. A leaked Git token lets someone push to your repository as Hatchdoor, and gives them no way into Hatchdoor.

## Signing in

Every request to the web app and the HTTP API needs a sign-in: Settings, model setup, and every `/api/v1/vaults/...` route. A request from the computer Hatchdoor runs on is no exception. Behind a proxy on the same machine every visitor looks like that computer, so trusting it would let all of them in.

### The first admin

A fresh install has nobody on file, so nobody can sign in. At its start Hatchdoor writes a one-time **setup link** to `setup-link.txt` in its state folder, readable only by the user Hatchdoor runs as. The log names that file and never shows the link. Whoever opens the link chooses a sign-in name and a password, adds a code from their phone and becomes the first admin. Being able to read that file is the proof that they run the server.

A link works once, for 24 hours, and only the newest one works. `hatchdoor --setup-link`, run on the server, prints a fresh one and keeps it in `setup-link-fresh.txt` beside the first file. Once somebody is on file, no setup link works and the command refuses to make one. Anyone who opens Hatchdoor without the link before that sees a page that says it isn't set up yet, and can read the manual.

After an update from 2.x, its web token opens the setup page too, because whoever knew it could already read and change everything. `people.json` holds a scrambled form of it until somebody finishes the setup, and from then on it opens nothing. Wrong tries slow down like those at a password. The first start of 3.0 also saves a copy of what 2.x needs: [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x]]. That copy can hold the MCP password of 2.x, readable. Treat it as secret at least until that password stops, 30 days after the first start: [[#The shared token from 2.x]].

### More people, and who is an admin

An admin adds a person under a sign-in name, and Hatchdoor shows an **invite link** once. The admin passes it on. It works once, for 7 days, and a newer one ends the one before. Whoever holds it chooses the password and adds the code from their own phone, so the admin never knows either. Like the setup link, it carries its code behind a `#`, which a browser does not send to a server, so it lands in no proxy's log. A link that no longer works gets one answer, whatever the reason.

Admins add, rename and remove people, help them back in and decide who else is one. All of them are equal. Hatchdoor refuses a change that would leave no admin, and asks for the code from the admin's phone before somebody becomes an admin or stops being one. A sign-in name that somebody used is never given to anyone else, so that an old line in the record below means one person for good. [[How to add people and choose admins]] walks through all of it.

### Who can open which Vault

Every Vault has an owner, and nobody else reads it until it is shared with them, to **Read** or to **Read and write**. It can be shared with one person or with a **group** of people. Someone who gets in more than one way has the highest of those levels. Only admins make groups and decide who is in them, and everyone on the server can see every group and its people. A group's page names only the Vaults the reader can open. [[How to share a Vault#Who can do what]] has the whole table. Hatchdoor checks it on every request, so somebody who is taken out of the list, or out of the group that let them in, loses the Vault at their next one, with no new sign-in needed.

A Vault that somebody has no access to is answered exactly like one that does not exist, on every route and in the stream of changes the browser listens to. Its name appears nowhere. Two Vaults cannot have the same name, though, so an owner who renames theirs to a name that is taken is refused.

An admin manages every Vault and reads only their own and the ones shared with them. An admin can give themselves access, which the owner sees in the list and which gets a line in the record below. This keeps an admin from reading by accident, and makes it visible when they do it on purpose. It does not stop someone who controls the server itself: they can open the files on its disk.

Only admins see and change this server's settings, choose the search model, see the folders on the server and hear about a new release.

### Where people's own Vaults are

Somebody who is not an admin can add Vaults, by name or from a Git address, and Hatchdoor puts each in their **home folder** in the people folder. They cannot name a folder on the server on any route, and Hatchdoor does not tell them where theirs is. Without that rule, anyone who can sign in could open somebody else's notes or a system folder by typing its path. Connecting a folder that is on the server already is for admins.

A home folder never becomes somebody else's. It keeps the name it was made with, it stays on disk when the person is removed, and their sign-in name is not given out again. The name of somebody who was removed before they ever joined is free again, and whoever gets it gets that folder. A Vault already in it does not open for them.

Hatchdoor moves or deletes a Vault's folder in two cases only. Giving a Vault to somebody else moves its folder into their home folder, and takes an admin or their admin key. Deleting the files of a removed Vault takes an admin who is signed in and the code from their phone. No agent can do that.

Home folders keep people apart in Hatchdoor and not on the disk. Every file belongs to the user Hatchdoor runs as, so whoever can open those folders on the server reads all of them.

An agent is held to the same rules, through the person it works for: [[#Agent keys]].

### Getting back in

An admin helps somebody who forgot a password with a **reset link**. It works once, for 24 hours, and it asks for the code from the person's phone before it takes a new password, so somebody who intercepts it still needs that phone. The code is asked first and counts for 15 minutes on that page. For a lost phone an admin removes the person's code instead, which ends all their sign-ins at once. A reset link for somebody without a code asks for none, and has them add a phone after the password.

Both ask the admin for the code from their own phone, and no admin can do either to themselves, so a browser an admin left open does not give anyone the admin's own account. Using a reset link ends all other sign-ins of that person. The old password works until then, so a link that was never used changes nothing. A link that no longer works gets one answer, whatever the reason.

`hatchdoor --reset-link <sign-in name>`, run on the server, prints a link that asks for neither the old password nor the old code. Being able to run it is the proof: whoever can, can already read and change the state folder. The command changes no password, signs nobody in and makes nobody an admin. [[How to get back in when you are locked out]] walks through every way back.

### The code from your phone

A password can be guessed, reused or read over a shoulder, so it opens nothing by itself. Every sign-in also asks for six digits from an authenticator app, and there is no way to skip that on a device you trust. The app and Hatchdoor share a key, and both work out the same six digits from it and the time. The digits change every 30 seconds. Hatchdoor takes each code once, so one that somebody saw you type is already spent.

Setup ends with adding that key to your app. Somebody who has no code yet adds one at their next sign-in, before anything else opens.

**An admin can let people choose.** With **Everyone needs a code from their phone** off, on the [[#The Security page|Security page]], people who are not admins may do without a code. Their password then has to be longer, as the next section says. Whoever has a code keeps it until they stop using it on their own page. An admin always needs one, also the only one on the server, because an admin's account opens the most. Somebody without a code who becomes an admin is signed out, and adds one at their next sign-in. When the switch goes back on, people without a code stay signed in and add one the next time they sign in.

### Passwords

A password has at least 8 characters, and at least 15 for a person who signs in with a password alone. Somebody whose password is shorter than that adds a code at their next sign-in, also while the rule above lets them off. Length is what makes one hard to guess, so Hatchdoor asks for no mix of letters, digits and signs, and never makes you change it after a while. It refuses the passwords people use most, from a list built into Hatchdoor. Any character counts, spaces too, long passwords are fine, and a password manager can fill the field in.

### An outside sign-in service

An admin can connect one service of their own, such as Pocket ID, where people sign in for several apps. It speaks OpenID Connect. [[How to connect a sign-in service]] is the guide, and this is what it can and cannot do to you.

**It vouches for an account, and Hatchdoor decides what that opens.** A person connects their own account while they are signed in here, after a proof, or on the setup or invite link that is for them. That link still has to work when they come back from the service. The link is between that person and the number the service gave the account, at that service alone. Nothing is matched by name or email address, so nobody gets in by taking somebody's name there. An account that belongs to nobody here opens a page that says so, and no person is made. The service cannot make anybody an admin, put them in a group or add them.

**Hatchdoor does the asking itself.** The browser goes to the service and comes back with a code that works once. The server trades it for a signed statement about the account, checks the signature, for whom it was made and when, and gives the browser the same cookie as after a password. The client secret and the statement never reach the browser. A trip has to end in the browser that began it, within ten minutes, so a link from somebody else cannot sign you in as them. One that connects an account or gives a proof counts only for the person who began it, also when somebody else signs in on that browser meanwhile.

**Signing out there signs you out here.** The service sends the server a message, and Hatchdoor acts on it only when the service signed it, for this Hatchdoor, and it has not run out. It ends the sign-in it names, or all that the person made through the service when it names only the person. It never touches a password, a sign-in made with one, or an agent key. Anyone can send something to that address, and without the signature nothing happens.

**A weak sign-in there still needs your code here.** Only a word that says a passkey or a second step was used takes the place of [[#The code from your phone|the code]].

**Skipping the sign-in page protects nothing.** With **Go straight to Pocket ID** on, the password box is still open to anyone, at `/sign-in`, and wrong guesses there [[#Wrong guesses|count as always]].

**What you accept with it:**

- Whoever takes over the service can sign in as anyone who connected an account there, an admin included.
- Somebody you remove at the service stays a person here, with their password, the sign-ins they made with it and their agent keys. Remove them in Hatchdoor too.
- Hatchdoor's server now contacts one more address: the service, when an admin connects or moves it, when somebody connects their account, at each sign-in through it, and now and then when a sign-out message arrives, for the keys to check it with. Anyone can send such a message, so Hatchdoor waits ten seconds before it asks the service again, or one second when the service did not answer.

### What a sign-in is

After a correct name, password and code the browser gets a cookie holding a long random code. The cookie is `HttpOnly`, so no script on a page can read it, and `SameSite=Lax`, so a browser does not send it along with a change another website asks for. The code is never part of an address, so it cannot leak through browser history, a shared link or a proxy's log. A cookie from a sign-in over HTTPS is also marked `Secure`, so the browser never sends it over plain HTTP. On a plain home address that mark is not possible, so somebody who can listen on your home network can copy the cookie. HTTPS at home closes that too.

A sign-in ends when you choose **Sign out** in **Settings** → **Your sign-in and agent keys**, when you sign that device out [[#Your own page|from another one]], and after 30 days at the latest. An admin can make those 30 days fewer on the [[#The Security page|Security page]], never more. Devices that signed in longer ago than the new number are signed out at once. Without **Keep me signed in on this device** it also ends when the browser closes, and after a day without use. A page left open that nobody touches does not count as use. It survives a restart of the server. When it ends while you are writing, the page hides the note and asks you to sign in again. What you typed stays in that browser until you are back. Somebody else who signs in there does not get it: [[How to edit notes with the live editor]] says how that works.

A wrong name, a wrong password and the name of somebody who was removed all get the same answer, and it takes about as long to give, so the sign-in page does not tell a stranger which names exist.

### Wrong guesses

Whoever guesses has to wait, and a wrong guess never locks a person out. After ten wrong guesses from one address within half an hour, that address waits 30 seconds after each further wrong one. The page then says "Too many wrong tries", with a countdown on the button. The wait goes away by itself.

What counts is a wrong password, a wrong code from an authenticator app, an agent key that does not work and a one-time link that does not work, all in one count. A password that is right after a typing mistake costs nothing. The same dead link or the same cancelled agent key, sent again and again, counts once in half an hour, and is one line in the log each time it counts.

Guessing at one person from many addresses is slowed too. After ten wrong guesses at one sign-in name within half an hour, with three or more addresses guessing, tries at that name are 30 seconds apart, wherever they come from. The answer is the same for a name that nobody here has, so the wait gives nothing away.

Somebody else's guesses do not hold you up in these cases:

- **A browser you signed in with before**, at a sign-in as you. It waits for its own wrong guesses only.
- **A device you are signed in on.** It waits for the wrong codes given on it.
- **An agent key or a one-time link that is right.** It always works at once. Both are so long that nobody gets one by guessing. [[#The shared token from 2.x]] is the exception, because somebody may have chosen it.

One case stays hard. While many addresses keep guessing at your name, a device you never signed in on shares the turns with all of them, and may not get one for as long as that goes on. Sign in with a browser you used before, or ask an admin for a [[How to get back in when you are locked out|reset link]]: neither waits for them.

Hatchdoor tells visitors apart by their address, so [[#Where a visitor comes from|name your proxy]]. Until then all its visitors share one count, and one stranger's guesses can make new devices of everybody wait.

An IPv6 visitor counts by the first half of their address, because one connection owns all addresses in the second half. A restart forgets the running counts. Hatchdoor keeps the totals of each day for 30 days in `instance.json`: how many wrong guesses of each kind there were, and at which people. An older day goes at the next sign-in or restart. A sign-in name that nobody here has adds to a number, and Hatchdoor writes that name down nowhere.

### The Security page

**Settings** → **Security** is for admins. It is a list of what keeps others out, with what needs a look first: whether somebody is guessing passwords, whether everyone needs a code, how long a sign-in lasts, whether connections are encrypted, and what agents may do. Each line opens a page.

- **What was tried** has the wrong guesses of the last 30 days, the people whose names were tried, and the changes to who can get in. A name that nobody here has is counted and never shown, because people sometimes type their password in the name field. Thirty or more wrong tries at one person, today and yesterday together, count as somebody guessing. So do thirty at names nobody here has, which put no square on the Settings button.
- **Signing in** has the rule about the code and the longest sign-in.
- **No outside sign-in service**, or the name of the one that is connected, is where you [[How to connect a sign-in service|connect one]]. It says how many people use it, and warns when no admin has a password.
- **How people reach this server** shows the address that Hatchdoor sees you at, the [[#Where a visitor comes from|trusted proxy]] and [[#HTTPS|"HTTPS only"]].
- **Not a public demo**, the last line, is where you [[How to set up a public demo#Pick whose view visitors get|pick the person]] visitors of a public demo would look around as. After the server was one, this line is the first and says until when, [[#When the demo is switched off|until you open it]].

After an update from 2.x two more lines can be there: one while agents still use [[#The shared token from 2.x|the shared token]], with the day it stops, and one while the server has no [[Install Hatchdoor with Docker Compose#Add the people folder to an older install|people folder]].

**Sign everyone out**, on the first of those pages, ends every sign-in on the server except the one in front of you. For one person, use **Sign out everywhere** on their page under **People and groups**. An admin never sees which devices somebody else has. Neither one stops agents: cancel their keys for that.

**A small square on the Settings button** means that something happened since you last opened the page: somebody keeps guessing at a name, there is a new admin or admin key, people were let off the code, somebody's password or code was reset, an admin removed somebody's account at the sign-in service, or that service was connected, changed or disconnected. The button then opens **Security**, and the square goes away for you. Other admins keep theirs until they look.

Letting people off the code, asking for it again, naming a proxy, "HTTPS only", connecting, changing or disconnecting a sign-in service, going straight to it and picking the person of a public demo ask for the code from your phone. No agent can change anything on this page, not even with an admin key.

### Your own page

**Settings** → **Your sign-in and agent keys** shows how you sign in, the [[#Agent keys|keys of your agents]] and every device you are signed in on: what it is, its address, when it signed in and when it was last used. You can sign out any one of them, or everything except the device in front of you. A device that is signed out loses your notes at its next request. [[Browse and review through the Web UI#Manage your own sign-in]] walks through it.

"At home" means that the request came from a [[#Where a visitor comes from|home address]], such as `192.168.1.20`. Behind a reverse proxy, every request arrives from the proxy. Until you name that proxy, the page says "through a proxy" and shows the proxy's address. From then on it shows the visitor's own.

**A change that somebody else could misuse asks for proof first.** Signing out another device, changing your password and moving your codes to a new phone ask for the code from your phone, in the same form. So do setting up a code, no longer using one, connecting an account at a sign-in service or removing it, making an agent key and letting one do more. After that, this device can make such changes for 15 minutes without another code. Once those minutes are over, a browser you left open gives somebody your notes, and they still need your phone to change how you sign in or to let an agent in. **Sign out** on the device in front of you asks for nothing, and neither does cancelling a key: stopping something is never held up.

**Without a code, your password is the proof.** Somebody [[#The code from your phone|whom the rule lets off]] types their password again where others type a code. Somebody with neither signs in at the [[#An outside sign-in service|sign-in service]] once more, and so can somebody without a code who forgot their password. Hatchdoor asks the service to make them really sign in again, and takes it only when the service says that this happened after Hatchdoor asked, give or take a minute for clocks that differ. A service that does not say when gives no proof. Somebody who needs a code has to sign in there with a passkey or a second step. For somebody with an authenticator app the code stays the only proof.

**A change of password or phone signs your other devices out**, unless you untick that in the form. So does it when you stop using a code. You can remove your password once an account at a [[#An outside sign-in service|sign-in service]] lets you in, and that account as long as you have a password. Either one signs out your other devices that came in with it. Nobody can remove their last way in.

**You hear about it afterwards.** When your password or your codes changed on another device, your password was added or removed there, your code was switched off there, somebody used a reset link for you, an admin removed your code, a device signed in as you for the first time, an account at a sign-in service was connected to your sign-in or removed from it, or an agent key of yours was made, changed or cancelled on another device or by an admin, Hatchdoor says so in a dialog the next time you open it: what happened, when, on which device and from where. **That was me** closes it for good. **That wasn't me** leads you through signing out everywhere else, changing your password, removing an account that somebody connected, and looking at your agent keys, because signing out stops no agent. The dialog stays until you answer it. The device that made the change does not get it, and neither does your very first device. You see a code or an account that an admin removed on every device you use. One answer counts for all your devices when it comes from a confirmed one. Your first device is confirmed, and so is each new one after **That was me** on a confirmed device. A device that is not confirmed answers for itself only, and your others still ask, so that somebody who got in cannot answer for you. When no confirmed device signed in during the last 30 days, or the fewer days an admin lets a sign-in last, any device answers for all.

To know a device again, Hatchdoor gives each browser a second cookie at its first sign-in. That cookie signs nobody in, no script can read it, and it stays for 400 days, also after signing out. A browser that clears its cookies counts as a new device.

### What is on disk

The state folder holds no password and no sign-in that anyone could use. `people.json` keeps a fingerprint of each password, made with Argon2id: a check can tell whether a password matches, and nothing can turn the fingerprint back into the password. `sign-ins.json` keeps a fingerprint of each cookie's code, with the address and the browser it was made from. An invite link and a reset link leave a fingerprint in `people.json` too, and one the command on the server printed leaves it in `reset-links.json`, so nobody can read a working link back from the disk. `agent-keys.json` does the same with each agent key.

Beside a [[#The three secrets|Git token]], three things about signing in are kept readable. The setup link is, because you have to read it there, and it is deleted when the setup is finished. The key behind each person's codes is too, in `people.json`, because Hatchdoor needs the key itself to work out the code. So is the client secret of an outside sign-in service that an admin connected in Settings, in `sign-in-service.json`, because Hatchdoor shows it to the service at each sign-in. One from `.env` is written to no file. Only the user Hatchdoor runs as can open those files. Somebody who copies it still lacks the passwords, but treat a copy or a backup of the state folder as a secret, and encrypt one that leaves your house.

`vault-access.json` says who owns each Vault and which people and groups it is shared with, with no names in it, and which folders Hatchdoor cloned a repository into. `vaults-on-the-move.json` is there while a Vault's folder moves to another person, or out of the way of a new Git address. It says where from and where to, with the Git addresses and without a token, and goes away once the move has ended. `vaults-being-added.json` is there for a moment while a Vault is added or becomes a clone. It says who added it, from which address and device, and which folder was made for it, and a server that stopped in between finishes with it at its next start. `removed-vaults.json` keeps what it takes to bring a removed Vault back, its Git token included, so only the user Hatchdoor runs as can open it, like `vaults.json`. The groups and who is in them are in `people.json`.

If `people.json`, `sign-ins.json`, `agent-keys.json` or `vault-access.json` is damaged or missing, or `sign-in-service.json` is damaged, Hatchdoor lets nobody in and says so in its log. It never starts over by itself, because then the next visitor could become the admin.

`activity.jsonl` in the same folder is the **activity record**. It gets one line for each of these, with the time, the person, the address and the browser:

- the setup is finished, with the name of the outside sign-in service when the first admin came in through it;
- somebody signs in;
- somebody adds an authenticator app at a sign-in, or moves their codes to a new phone;
- somebody changes, adds or removes their password, or stops using a code. Removing it lists the devices that signed out;
- somebody connects their account at the outside sign-in service, or removes it, with the name of the service and a list of the devices that signed out;
- the service says that somebody signed out there, with the devices that signed out here. The line names the server as the one who did it;
- an admin removes somebody else's account at that service, with the devices that signed out;
- an admin connects, changes or disconnects an outside sign-in service, or changes whether Hatchdoor goes straight to it. Each person whose sign-ins ended with it gets a line of their own. When the environment names one, another one or none any more, the next start writes the line and names the server as the one who did it;
- an admin adds a person, makes a new invite link, renames or removes someone, or decides who is an admin, with the name that person had then;
- somebody joins with an invite link, with the name of the service in the same way;
- an admin makes or cancels a reset link, or removes somebody's code, with a list of the devices that signed out;
- somebody uses a reset link, with a list of the devices that signed out. When the command on the server made it, the line names the server as the one who did it, and the person it was for;
- an admin adds, renames or removes a group, or puts somebody in one or takes them out, with the name it had then. Somebody who is removed gets such a line for each group they were in;
- somebody renames a Vault, changes its settings, pauses it or resumes it, or asks for a recovery branch. For settings the line names the ones that changed, such as `repository_url`, and never what they are set to;
- an admin signs somebody out everywhere, or signs everyone out. Making a sign-in last fewer days gets a line for each person it signed out;
- an admin lets people do without a code, on a line of its own;
- an admin changes settings of the server, with the names of the settings and never their values. When a setting that you can also change on the **Settings** page was changed in the environment instead (`.env` or the Compose file), the next start writes the line and names the server as the one who did it;
- somebody adds a Vault or removes one, and an admin brings one back, deletes its files, takes it off the list or gives one to somebody else;
- a Vault is shared with somebody or with a group, what they can do with it changes, or that ends, also when the Vault is removed or given away or the person or the group is removed, with the Vault, the person or the group and what they could do before and after. An admin who gives themselves access is in it too;
- somebody leaves a Vault;
- somebody makes, changes or cancels an agent key, or an admin or an agent does it for them, with whose key it is, its name, and what it could do before and after. Removing a person cancels their keys, and taking the admin role away cancels their admin keys, and each gets such a line;
- somebody signs out other devices of theirs, with a list of those devices. A change of password or phone that signs them out lists them in its own line.

When an agent did it, the line names the person and the key.

**Sign out** on the device you are using is not in it, and neither are wrong guesses, which are [[#Security lines in the log|lines in the log]]. Changes to notes are not in it either: those are in the history of a Vault with Git, with who made them (see [[How to set up a Git-backed Vault#Where each change came from]]). A Vault without Git keeps no record of who changed what.

Hatchdoor only ever adds to the record, and writes each entry to its log as well. An entry keeps the names of that day, and stays when the person, the Vault, the group or the key it names is gone. The [[#The Security page|Security page]] shows the few lines about who can get in. No page in the app and no agent tool shows the rest in this version. To read it, open the file on the server.

### Changes sent from another website

A web page you visit must not be able to change your notes through the browser you are signed in with. Beside the cookie's own protection, Hatchdoor refuses a change (any request that is not a read) with `403` when the browser says that another website sent it:

- When the browser sends `Sec-Fetch-Site`, only `same-origin` and `none` pass.
- Otherwise, when it sends `Origin`, that must be the address the request was sent to, or **Public address** (`HATCHDOOR_PUBLIC_URL`).
- A request with neither header does not come from a web page. `curl` is one, and it still needs a sign-in.

If a proxy in front of Hatchdoor changes the `Host` header, set Public address, or your own changes can be refused. `/mcp` keeps its own Origin check, described below.

That check does not stop a website from showing Hatchdoor inside an invisible frame and lining its buttons up under something you think you are clicking (clickjacking): the clicks happen on Hatchdoor's own page. Every response therefore tells the browser to draw Hatchdoor inside no other page. A side effect is that Hatchdoor cannot be embedded in a dashboard or a Home Assistant panel; see [[How to troubleshoot common problems#Hatchdoor won't show inside another page]].

### What the browser is told

Every answer carries headers that hold the browser to a few rules, on every install:

- Scripts come from Hatchdoor's own address, as files, and never from inside a page. A note that smuggles in a script cannot run it. A page talks to Hatchdoor's own address only. So a note shows pictures from other websites, and no longer the pages of a PDF from one: link to that PDF instead. A demo that counts its visits adds the address of its Umami server to both.
- No other page shows Hatchdoor in a frame.
- The browser does not guess what kind of file it got, and tells no other website which page of Hatchdoor a link was on.

With [[#HTTPS|"HTTPS only"]] on, answers over HTTPS also tell the browser to use nothing else at this address (`Strict-Transport-Security`).

### Behind a sign-in proxy

Hatchdoor marks each `401` it sends for want of a sign-in with `X-Hatchdoor-Auth: required`. A sign-in proxy in front of Hatchdoor, such as Cloudflare Access, may refuse a request before Hatchdoor sees it. The browser opens Hatchdoor's sign-in page only for a marked refusal, and otherwise sends you to sign in with the proxy. The two sign-ins stay separate locks: passing one does not open the other.

## Agent keys

An agent gets in with an **agent key**, which one person made for it and which works for that person alone. Hatchdoor shows the key once and keeps only a fingerprint of it, so nobody can read it again, not even an admin or somebody who copies the state folder. Every key starts with `hdk-`, so that a tool that looks for leaked secrets can recognise one.

**A key never does more than its person.** It has a level, **Read**, **Read and write**, **Manage** or **Admin**, and it reaches every Vault its person can reach or only the ones they picked. On each Vault the lower of the two counts, the key's level or the person's. Hatchdoor works that out again at every call, so a Vault that is no longer shared, a person who left a group and a person who was removed all count at the next one. A Vault the key does not reach is answered exactly like one that does not exist, in every tool.

**A key stops** when somebody cancels it, when its end date passes and when its person is removed. An admin key also stops, for good, when its person is no longer an admin. Its person or an admin can cancel it, without any code. A cancelled key cannot come back.

**Only two levels reach past notes.** At **Read** and **Read and write** a key does nothing but read and change notes. At **Manage** it also does an owner's work on the Vaults its person owns, and adds Vaults in their home folder. An **admin key** does an admin's work: people who are not admins, their ways in and their keys, the groups, every Vault, and the ordinary settings. It also makes, changes and cancels the other keys of the admin it works for, up to **Manage**. That admin reads about each of these in **Since you were last here**, with the name of the agent's key. It cannot open Settings or anybody's own page in the web app. An agent types no code from a phone, because its key is its proof. That is why only an admin makes an admin key, for an agent of their own, after typing their code, and why it lasts a year at most.

**What no key does, an admin key included.** An agent can be tricked by what it reads, so these take a person in the web app:

- make somebody an admin, take the role away or remove an admin;
- change how an admin signs in, their reset link and their codes included;
- make, change or cancel an admin key, or turn another key into one. So an admin key cannot make itself last longer either;
- make, change or cancel any key of an admin it does not work for, because such a key acts as that admin;
- delete the files of a removed Vault, or take one off that list;
- connect a folder outside the Vault mount, or list the folders of the server. A Vault an admin once connected from outside it and then removed is the exception: an admin key can bring that one back;
- change the settings that protect the server: those of the [[#The Security page|Security page]], the two switches below, the public address, the list of allowed origins and the usage report.

An admin key does not read every Vault. It can share one with its own admin and read it then. The owner sees that in the Vault's list, and it gets a line in the activity record.

**If an admin key leaks**, cancel it, and then look for what it left behind. A key it made for its own admin, or for somebody else, goes on working. Go through the keys of everyone under **Agent access (MCP)**, cancel each one nobody knows, and look in the activity record for what else was done with the leaked key.

Two switches in **Agent access (MCP)** count for every key at once. Changing either asks an admin for the code from their phone:

- **Let assistants connect (MCP)** (`HATCHDOOR_MCP_ENABLED`): off on a fresh install. While it is off no key works, and `/mcp` returns `404`, as if the endpoint did not exist.
- **Let assistants change notes** (`HATCHDOOR_MCP_WRITE_ENABLED`): on on a fresh install, where each key's own level decides. Off, every key only reads, whatever its level. [[MCP tools reference]] lists the tools each level allows.

The two leave the keys as they are, so turning one on again gives everyone back what they had.

MCP also checks the request's `Origin` header against an allow-list (`HATCHDOOR_MCP_ALLOWED_ORIGINS`) as a defense against DNS-rebinding attacks, and validates the `MCP-Protocol-Version` header. Neither is a secret. Both run before Hatchdoor looks at the key, on every request.

### The shared token from 2.x

After an update from 2.x, its MCP password (`HATCHDOOR_MCP_BEARER_TOKEN`) goes on working for 30 days as an agent key with the name **Shared token from 2.x**, so that no agent stops on the day of the update. The 30 days count from the first start of 3.0, also when you went back to 2.x in between. It is at **Manage** when **Let assistants change notes** was on under 2.x, and at **Read** when it was off. An install where agents were switched off gets no such key.

It differs from the other keys in these ways:

- Until somebody finishes the setup it belongs to nobody and reaches every Vault. Then it belongs to the first admin and reaches what they can.
- It can only lose: an earlier end, a lower level, fewer Vaults, or cancelled. Nobody can extend it, raise it, rename it or make a second one, and a changed or new `HATCHDOOR_MCP_BEARER_TOKEN` does nothing.
- At **Manage** it also connects a folder inside the Vault mount, as every agent could on 2.x. No other key below **Admin** does that. Once it is limited to some Vaults it adds none, and gives none another folder or repository. It also stops choosing folders when the person who has it is no longer an admin.
- Its changes name the key and no person, because every agent of 2.x had the same token.
- `agent-keys.json` has it in the slow scrambled form of a password, because somebody may have chosen it themselves. Wrong tries at it slow down like those at a password, and the right one waits with them at an address it has not come from since the last restart.

The two switches above count for it too. **Security** has a line for it as long as it works. Everybody who knew the old password can use it until then, so give each agent its own key soon: [[How to upgrade Hatchdoor#Give each agent its own key]].

### Where a key works outside `/mcp`

Two HTTP routes accept an agent key as well as a sign-in, so an agent that holds its key can upload and download attachments. Every other route refuses it. Both read the current settings on every request, so turning MCP off shuts them at once, with no restart:

| Route | Accepts an agent key | Why that gate |
| --- | --- | --- |
| `POST /api/v1/vaults/{vault_id}/attachments` (upload) | with read and write on that Vault, while MCP **and** MCP writes are enabled | It writes. Turning write mode off has to close it, or the setting would mean nothing here. |
| `GET /api/v1/vaults/{vault_id}/assets/{*path}` (download) | with read on that Vault, while MCP is enabled | It reads, so write mode does not matter. A key gets less here than a sign-in does, as described below. |

The key travels only in the `Authorization` header on both, never in the address.

On the download route a key is held to the **same limits it has over `/mcp`**, so the URL is no way around them:

- **Size.** It can read up to `HATCHDOOR_MCP_MAX_BASE64_BYTES` (5 MiB by default), the setting `get_attachment`'s base64 encoding is held to, and not the route's own, much larger limit. Base64 also stops at about 5.95 MiB, what one MCP reply can carry, so above that the URL is the only way to fetch a file, and still no further than the setting. An attachment over that returns `413`. Lower the setting and both paths follow.
- **Rate.** The request spends the key's own quota and the same concurrency budget an MCP tool call spends, drawn from the same counter, and gets `429` with `Retry-After` when it runs out. Fetching through the URL does not give a second allowance.

A signed-in request is held to neither limit. It comes from the browser, which already has the whole Vault.

### Transfer links

Those two routes help a client that holds its key. An agent running inside an MCP client usually does not: the client keeps the key and the server's address in its own configuration and never shows them to the model. Giving the agent the key is the wrong fix: the key opens every Vault it reaches, and it would end up in shell commands and transcripts.

So an authenticated MCP call can mint a **transfer link** instead. `get_attachment` returns one for downloading a file, and `create_upload_link` returns one for uploading a file to one named path. A link is a full address that carries its own credential, and it allows far less than the key behind it:

- **One file, one direction.** A download link reads one attachment in one Vault. An upload link writes one file to one path, whether or not it may replace an existing file fixed when it was minted, once. A link that replaces a note also carries the note's content hash, signed in when it was minted, and writes only if the note still has it, so a link can never overwrite an edit made since the agent last read the note.
- **Five minutes.** Every link expires five minutes after it is made. The time is checked when a transfer starts, so a slow upload that started in time finishes.
- **It stops with its key.** A link names the agent key that asked for it, and Hatchdoor checks what that key can do when the link is used. A key that was cancelled or has ended takes its links with it, and one that lost the Vault can no longer use them there. An upload counts as that person's and that key's. Links are signed with a random code that lives only in memory, so a restart ends every link already handed out. Each request also re-reads the live settings: MCP off refuses every link, and **Let assistants change notes** off refuses every upload link.
- **No bigger allowance.** A download through a link spends the quota of the key behind it and is held to the same `HATCHDOOR_MCP_MAX_BASE64_BYTES` ceiling as a key on the download route above. An upload keeps `HATCHDOOR_MAX_ATTACHMENT_BYTES`. A link reaches only what `get_attachment` itself would return.
- **Kept out of logs.** The link's signature is redacted from the server's request log.

A leaked link exposes one file, or one upload slot, for at most five minutes. A leaked agent key exposes the Vaults it reaches until somebody cancels it.

Links are built on **Public address** (`HATCHDOOR_PUBLIC_URL`) when it is set. Otherwise they use the address the agent reached the server on: the scheme and host a proxy reports in `Forwarded`, else in `X-Forwarded-Proto` and `X-Forwarded-Host`, else `http` and the request's own `Host`. Hatchdoor trusts these headers from any sender, because the link goes back only to the caller who sent them, and reads them for nothing else. A value that is not `http`/`https` or not a plain host is ignored. Set the public address when your proxy sends none of these headers or serves Hatchdoor under a path.

> [!note]
> Your password and your agents' keys have nothing to do with each other, on purpose. A leaked key gives no access to Settings or the Web UI, and changing your password stops no agent. Give an agent a key and never your own password. An agent has no need for Settings.

## Where a visitor comes from

Three rules depend on the address of a visitor: the count of wrong guesses, where plain HTTP is accepted, and what your own page calls "at home". A home address is one that nobody can have on the open internet: the computer Hatchdoor runs on, the private ranges (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), addresses a device gives itself without a router (`169.254.0.0/16`), and `100.64.0.0/10`, which VPNs such as Tailscale use. For IPv6 those are `::1`, `fc00::/7` and `fe80::/10`.

**Behind a proxy, name it.** A reverse proxy or a tunnel hands every request on from its own address, and says in a header who the visitor was. Anybody can write such a header, so Hatchdoor believes it from one place only: the address or range under **Trusted proxy** in **Settings** → **Security** → **How people reach this server**, or in `HATCHDOOR_TRUSTED_PROXY`. That page shows which program your own request came through. A range covers every computer and container in it, so then [[Install Hatchdoor with Docker Compose#Behind a reverse proxy|let only the proxy reach Hatchdoor's port]]. Until the proxy has a name, Hatchdoor takes everyone at your `https://` address for a visitor over plain HTTP. When you name it, they sign in once more there, and the admin who names it in Settings stays signed in. From there it reads two headers:

- `X-Forwarded-For`, the visitor's address. With several in it, the last one counts: the named proxy wrote that one itself.
- `X-Forwarded-Proto`, `http` or `https`. Without it the request counts as plain HTTP.

It does not read the `Forwarded` header for this. When the named proxy does not say who the visitor was, Hatchdoor cannot see them. They count as home, and all of them share one count of wrong guesses.

Without a named proxy, the address of the connection counts and those headers do nothing here. Behind a proxy at home every visitor then looks like somebody at home.

That matters most when the proxy or tunnel adds no HTTPS. A visitor from the internet then arrives from a local address, over plain HTTP, and Hatchdoor cannot tell them from somebody at home, so it lets them sign in. Their password has crossed the internet unencrypted by then. [[#HTTPS|"HTTPS only"]] closes that: it refuses every request Hatchdoor does not know to be HTTPS, from home too. The one exception, a connection that starts on the server itself, is described there.

### What Docker and Podman pass on

A container sees the address that the container software hands on, and that is not always the visitor's. We checked these with a small server in a container, asked from the same computer and from another one:

| Set-up | What Hatchdoor sees |
| --- | --- |
| Docker on Linux (29.10) | The visitor's address for IPv4. For the computer itself, and for every IPv6 visitor when the container has no IPv6 address, the container network's gateway, such as `172.18.0.1`. |
| Docker on Linux, rootless (29.10, with slirp4netns) | The gateway, for everybody. |
| Podman, rootful (5.7) | The visitor's address for IPv4. The gateway for the computer itself. IPv6 not checked. |
| Podman, rootless (5.7), a container started by itself | The visitor's address for IPv4. |
| Podman, rootless (5.7), on a network of its own, which Podman Compose makes | One container address, such as `10.89.0.2`, for everybody. |
| Podman, rootless, with `slirp4netns`, the default before Podman 5 | `10.0.2.100`, for everybody. Checked by choosing that network in 5.7, not with an older Podman. |
| Docker Desktop on Windows or macOS | Not checked. |

Where the table says "for everybody", a visitor from the internet looks like somebody at home. Plain HTTP from outside is then not refused, and everybody shares one count of wrong guesses. Do not forward a port of your router to such a set-up. Put a proxy in front, name it, turn "HTTPS only" on, and [[Install Hatchdoor with Docker Compose#Behind a reverse proxy|let nothing but the proxy reach Hatchdoor's own port]].

## HTTPS

Over plain HTTP, whoever sits between a browser and Hatchdoor can read the password, the code and the notes. At home that is your own network. Outside it is anybody, so Hatchdoor accepts plain HTTP from a [[#Where a visitor comes from|home address]] and refuses it from everywhere else, browsers and agents alike. A browser gets a page that says so, and an agent gets an error that names HTTPS as the reason. Only the files the page is drawn with and the open pages of the manual still answer.

Hatchdoor does not do HTTPS itself: the proxy or tunnel in front of it does, and tells Hatchdoor so. [[How to put Hatchdoor on the internet]] has a recipe for each common one.

**"HTTPS only"** (**Settings** → **Security**, or `HATCHDOOR_HTTPS_ONLY`) refuses plain HTTP from home too. It is off unless you turn it on. Settings turns it on only when you are there over HTTPS yourself, so that you cannot shut yourself out with it. One thing still gets in over plain HTTP: a connection to `localhost` that starts where Hatchdoor itself runs, and that no proxy handed on. Installed without a container, that is a browser on the server that opens `http://localhost:42824`. When your proxy runs on the same computer and you named `127.0.0.1`, Hatchdoor takes that browser for the proxy and refuses it too. In a container it is the inside of the container, because a browser on the same computer reaches Hatchdoor through the container network. If you are shut out later, because your HTTPS address broke, set `HATCHDOOR_HTTPS_ONLY=false` in `.env` and start Hatchdoor again. That wins over what Settings says.

Turn it on once HTTPS works, and with the proxy named. Without a named proxy Hatchdoor cannot see that anybody arrives over HTTPS, refuses them all, and says so in the log at its start. A browser that opened Hatchdoor over HTTPS while it was on keeps using HTTPS for this address for a year, also after you turn it off.

A sign-in made over HTTPS has a cookie of its own, which the browser never sends over plain HTTP. Somebody who opens Hatchdoor at its `https://` address and at its plain one at home signs in once at each.

## On the internet

Hatchdoor is made to be reached from the internet, with HTTPS in front of it. Anyone can then open the sign-in page, and this is what keeps them there:

- **HTTPS.** Once [[#Where a visitor comes from|the proxy is named]], nobody from outside gets to sign in without it, and no agent gets in.
- **[[#The code from your phone|A code from a phone]]** after the password, so that a stolen or guessed password is not enough. The switch that asks everyone for it is on unless an admin turns it off.
- **[[#Wrong guesses|A wait after ten wrong guesses]]**, for each address and for each sign-in name.
- **A sign-in that ends**, [[#What a sign-in is|after 30 days at most]].
- **[[#Agent keys|A key for each agent]]**, which does no more than its person may.
- **[[#Security lines in the log|A line in the log]]** for each wrong guess, which fail2ban or CrowdSec can act on.

What Hatchdoor leaves to the proxy in front is the certificate and protection against floods of requests. [[#What's open without signing in]] lists what a stranger can see.

[[How to put Hatchdoor on the internet]] has the steps.

## Security lines in the log

Each wrong guess, each try that had to wait and each request refused for want of HTTPS is one line in the log. Other refusals are not, such as a change another website asked your browser for: the address there is your own. The lines have a fixed format, so that a tool such as fail2ban or CrowdSec can block an address in your firewall:

```text
Security: event=<event> address=<address>
```

| Event | What happened |
| --- | --- |
| `wrong_password` | A sign-in name and a password that do not go together, or a wrong current password |
| `wrong_code` | A wrong code from an authenticator app |
| `wrong_agent_key` | An agent key that does not work |
| `wrong_link` | The code of an invite or reset link that does not work, or of a setup link or the web token of 2.x while nobody has set Hatchdoor up |
| `too_many_tries` | A try that was refused because it had to wait |
| `plain_http_refused` | Plain HTTP from outside the home network, or from anywhere with "HTTPS only" on |

The address is an IPv4 or IPv6 address in its short form, or `unknown` when Hatchdoor cannot see it. What somebody typed is never in the line.

**This format is a promise.** The word `Security:`, the two fields, their order and the names of these events stay as they are until a new major version. A later version may add events, and fields after `address`. What stands before `Security:` on the line, such as the time and the level, is not part of the promise. The lines are warnings, so a `RUST_LOG` that hides warnings hides them too.

For fail2ban, save this as `/etc/fail2ban/filter.d/hatchdoor.conf`. It reads the lines as Hatchdoor prints them, and as Docker keeps them in a container's `-json.log` file:

```ini
[Definition]
failregex = ^(?:\{"log":")?\S*\s+\S*\s*WARN\S* (?:\S*request\S* )?Security: event=(?:wrong_password|wrong_code|wrong_agent_key|wrong_link|too_many_tries) address=<ADDR>(?:\\n|$)
```

It leaves out `plain_http_refused`, because that is usually somebody who followed an old address.

Before you let a tool block addresses:

- **Name your proxy first.** Otherwise the address in every line is the proxy's, and blocking it shuts everybody out. The same goes for a set-up where [[#What Docker and Podman pass on|everybody has one address]].
- **Block where the visitor connects.** Behind a proxy on another computer, that is the proxy's firewall and not this one's.
- **With Docker, block in the right list.** Docker handles the ports it publishes before the firewall's usual rules. In fail2ban, add `chain = DOCKER-USER` to the jail.

## Git HTTPS credentials

Each Vault's remote can have an HTTPS token that Hatchdoor signs in with when it fetches or pushes. The token is write-only: once saved, no read returns it, and Hatchdoor's own debug output hides it. An edit to a Vault says `keep`, `remove` or `replace` for the credential, so a stored token never has to be sent back to you and resent to survive the edit. [[HTTP API reference]] has the request shape.

This token signs Hatchdoor in to the remote. It signs nobody in to Hatchdoor, and plays no part in the sign-in and agent key checks above. Whoever holds it can do what the remote allows that token, and nothing in Hatchdoor.

## What's open without signing in

`/health`, `/ready`, and `/api/startup-status` never need a sign-in or a token. They are liveness and readiness probes for tools that have neither, such as a container orchestrator or a load balancer. They report whether the process is up and how indexing stands, never Vault content.

The manual is open too. Every instance serves this manual as plain Markdown at `/docs/<page>.md`, with an index at `/docs/index.md`, a word search at `/docs/search`, and an `llms.txt` list of pages, so an agent can read it with an ordinary web fetch. These addresses serve only the manual built into the running version. They never serve Vault content, Vault names or paths, settings or tokens, and you cannot turn them off. A page of the manual can be marked private: such a page answers only somebody who is signed in, and never shows up in `llms.txt`, the index or search for anyone else. This is how a page that names the running version stays off the open addresses.

The page and the routes for signing in are open as well, since they are how you come to have a sign-in. They say whether this Hatchdoor is set up, how many days a sign-in lasts and the name of the sign-in service on the button, and nothing else about it.

## An external search model

Off by default. When `.env` names an external search model (`HATCHDOOR_SEARCH_MODEL_URL`), Hatchdoor sends every piece of every note it indexes, and every search by meaning, to that address, with the key from `HATCHDOOR_SEARCH_MODEL_API_KEY` if one is set. That server can be another machine or a paid service, and Hatchdoor has no say in what it keeps. Hatchdoor logs a line naming the address at every start, and **Settings** shows it. The key is never shown, logged or stored with the index. `/api/startup-status`, which needs no token, says only that an external search model is being reached, never its address or name. See [[Settings and environment variables reference#External search model (environment-only)]].

## The update check

With **Tell me about new releases** on, Hatchdoor sends one request a day to GitHub's public Hatchdoor release list, carrying your IP address and the user-agent `Hatchdoor`, nothing else; it is off by default (see [[How to upgrade Hatchdoor#Hear about new releases]]).

## The usage report

The usage report is telemetry, and it is off unless you turn it on. With **Send a usage report** on, Hatchdoor sends one small report a day to `https://telemetry-hatchdoor.battercloud.cc`, a collector run by Hatchdoor's maintainer. The report says what the install runs on and which parts of Hatchdoor it uses, as fixed words, yes or no answers and ranges, with a random install ID. It carries nothing about your notes, your Vaults' names, your machine or any token. [[Usage report reference]] lists every field, and Settings shows the exact report before you decide.

The first request goes within a minute of turning the report on. After that Hatchdoor makes at most one successful request in any 24 hours, and tries again an hour after one that failed. Each is a single `POST` that carries your IP address, the user-agent `Hatchdoor` and the report, and Hatchdoor uses nothing from the answer beyond whether the report got through. While the report is off, and in a public demo, no request is made at all.

## A public demo

A public demo (`HATCHDOOR_DEMO_MODE=true`) is a server that anyone can look around in without signing in, and where nothing can be changed. The switch is in the setup file on the server, because no screen and no agent may open a server to everyone.

What visitors see depends on the **demo person**, one person of the server whom visitors look around as:

- **With a demo person** visitors see the whole app as that person does: the same Vaults, Settings, people and groups, sharing, agent keys and devices. Nothing on screen says that it is a demo.
- **With nobody picked** visitors get the notes of every Vault that is on, also of Vaults that are shared with nobody. There is no Settings. Notes in a demoted folder are left out everywhere, and so is any file in one.

[[How to set up a public demo]] has the steps. Use a server made for it, with invented people and Vaults that anyone may read. Everybody's sign-ins, keys and sharing are kept while the demo is on, and nobody can use them.

### What visitors never see

- **Where things are on the server.** Every folder path is left out, and so is the list of folders in **Add a Vault**.
- **Network addresses other than the visitor's own.** That covers the Git address of a Vault, the trusted proxy, the outside sign-in service, an external search model, and the address beside a device or an entry.
- **Links that open something**, such as an invite or a reset link. A demo makes none.

The server leaves the first two out of its answers, and the app shows "hidden in a demo" in their place. When something can't be read, visitors are told so without the reason, since that can name a folder or an address. Names, notes, group names and the names of agent keys are shown as they are, so keep those fit for everyone.

A demoted folder is no hiding place on a demo with a demo person. Its notes stay out of an ordinary search, and visitors open them from the sidebar, the graph or a link, as that person does.

### What else is different

- **Every change is refused**, with `403 demo_read_only`, before Hatchdoor asks for a code. The buttons that change a note are not shown. Forms in Settings open and can be filled in, except for a field for a password or a secret. The last step says "This is a demo. Nothing can be changed here." above the form's buttons, keeps what was typed and leaves only **Close**. In the **Share** window it says so under the row that adds someone. A change that takes one press, or that you save on a page which is no form of its own, such as a Vault's page, says the same in a card in the corner.
- **No agent key works**, and an agent that tries is told that the server is a public demo.
- **Plain HTTP works from everywhere**, because no password or key travels. **HTTPS only** still ends that. HTTPS is still the better choice: over plain HTTP a network in between can change what a visitor reads.
- **The sign-in page is gone.** Its address leads to the front page, and so do those of the setup, invite and reset links.
- **The update check and the usage report never run.**
- **A shared link gets a preview** in a chat app: a title, a short description and a picture. A note's link previews that note's title and opening words, and only for a note a visitor can open. The picture and the page's own address appear only when **Public address** (`HATCHDOOR_PUBLIC_URL`) is set, because Hatchdoor never builds them from the `Host` or forwarded headers a request carries.
- **Visits can be counted with Umami**, when both `HATCHDOOR_DEMO_UMAMI_SCRIPT` and `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID` are set. The app then loads that one script on every page, so visitors' browsers contact the Umami server the operator named. It sets no cookie and asks for no consent.

On a server that is no demo the Umami settings are ignored, so a regular install never makes a visitor's browser contact an outside service. The page there is the same file for every address and names no note.

### When a demo does not start

Hatchdoor stops with the reason in its log, and publishes nothing, when the switch is on and:

- agents can connect (**Let assistants connect**, `HATCHDOOR_MCP_ENABLED`) while nobody is picked. That is what a household's own server looks like when it is switched by mistake.
- a Vault that is on syncs both ways with Git. **Pull-only** and **Local history** are fine.
- nobody on the server has the name in `HATCHDOOR_DEMO_PERSON`, or the person who was picked is gone.
- the files that hold the people of the server are damaged or missing.

An admin who removes the demo person is warned first. After that nobody is picked, so a demo would show the notes of every Vault.

### When the demo is switched off

Hatchdoor tells every admin that the server was public, in case somebody else turned the switch on. At their next visit, a message says from when to when, and as whom visitors looked around. If nobody was picked, it says that anyone could read the notes of all Vaults. Each admin sees it once.

On top of **Settings** → **Security** a line says the same. It stays until that admin opens **Public demo**, which has the dates too.

The time runs from the first start with the switch on until the demo stopped. A demo that was cut off, by a power cut for instance, could not note when it stopped, and counts as public until the next start without the switch. A restart that leaves the switch on and shows the same person does not begin a new time.

---

Related: [[Connect your agent]] · [[HTTP API reference]] · [[MCP tools reference]]
