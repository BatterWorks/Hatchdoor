---
tags: [type/explanation, topic/security]
---

# The security model

People sign in with a name, a password and a code from their phone, each agent uses a key that its person made for it, and each Git-backed Vault may hold a token Hatchdoor uses to reach its remote. Give an agent a key of its own, let it change notes only when you need that, and never put Hatchdoor directly on the internet.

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

### Passwords

A password has at least 8 characters, and would need 15 for a person who has no code. Length is what makes one hard to guess, so Hatchdoor asks for no mix of letters, digits and signs, and never makes you change it after a while. It refuses the passwords people use most, from a list built into Hatchdoor. Any character counts, spaces too, long passwords are fine, and a password manager can fill the field in.

### What a sign-in is

After a correct name, password and code the browser gets a cookie holding a long random code. The cookie is `HttpOnly`, so no script on a page can read it, and `SameSite=Lax`, so a browser does not send it along with a change another website asks for. The code is never part of an address, so it cannot leak through browser history, a shared link or a proxy's log.

A sign-in ends when you choose **Sign out** in **Settings** → **Your sign-in and agent keys**, when you sign that device out [[#Your own page|from another one]], and after 30 days at the latest. Without **Keep me signed in on this device** it also ends when the browser closes, and after a day without use. A page left open that nobody touches does not count as use. It survives a restart of the server. When it ends while you are writing, the page hides the note and asks you to sign in again. What you typed stays in that browser until you are back. Somebody else who signs in there does not get it: [[How to edit notes with the live editor]] says how that works.

A wrong name, a wrong password and the name of somebody who was removed all get the same answer, and it takes about as long to give, so the sign-in page does not tell a stranger which names exist.

### Your own page

**Settings** → **Your sign-in and agent keys** shows how you sign in, the [[#Agent keys|keys of your agents]] and every device you are signed in on: what it is, its address, when it signed in and when it was last used. You can sign out any one of them, or everything except the device in front of you. A device that is signed out loses your notes at its next request. [[Browse and review through the Web UI#Manage your own sign-in]] walks through it.

"At home" means that the request came from a private address, such as `192.168.1.20`. Behind a reverse proxy at home, every request arrives from the proxy, so the page says "through a proxy" and shows the proxy's address.

**A change that somebody else could misuse asks for proof first.** Signing out another device, changing your password and moving your codes to a new phone ask for the code from your phone, in the same form. So do making an agent key and letting one do more. After that, this device can make such changes for 15 minutes without another code. Once those minutes are over, a browser you left open gives somebody your notes, and they still need your phone to change how you sign in or to let an agent in. **Sign out** on the device in front of you asks for nothing, and neither does cancelling a key: stopping something is never held up.

**A change of password or phone signs your other devices out**, unless you untick that in the form. You cannot remove your password: it is your only way in.

**You hear about it afterwards.** When your password or your codes changed on another device, somebody used a reset link for you, an admin removed your code, a device signed in as you for the first time, or an agent key of yours was made, changed or cancelled on another device or by an admin, Hatchdoor says so in a dialog the next time you open it: what happened, when, on which device and from where. **That was me** closes it for good. **That wasn't me** leads you through signing out everywhere else, changing your password and looking at your agent keys, because signing out stops no agent. The dialog stays until you answer it. The device that made the change does not get it, and neither does your very first device. You see a removed code on every device you use. One answer counts for all your devices when it comes from a confirmed one. Your first device is confirmed, and so is each new one after **That was me** on a confirmed device. A device that is not confirmed answers for itself only, and your others still ask, so that somebody who got in cannot answer for you. When no confirmed device signed in during the last 30 days, any device answers for all.

To know a device again, Hatchdoor gives each browser a second cookie at its first sign-in. That cookie signs nobody in, no script can read it, and it stays for 400 days, also after signing out. A browser that clears its cookies counts as a new device.

### What is on disk

The state folder holds no password and no sign-in that anyone could use. `people.json` keeps a fingerprint of each password, made with Argon2id: a check can tell whether a password matches, and nothing can turn the fingerprint back into the password. `sign-ins.json` keeps a fingerprint of each cookie's code, with the address and the browser it was made from. An invite link and a reset link leave a fingerprint in `people.json` too, and one the command on the server printed leaves it in `reset-links.json`, so nobody can read a working link back from the disk. `agent-keys.json` does the same with each agent key.

Beside a [[#The three secrets|Git token]], two things about signing in are kept readable. The setup link is, because you have to read it there, and it is deleted when the setup is finished. The key behind each person's codes is too, in `people.json`, because Hatchdoor needs the key itself to work out the code. Only the user Hatchdoor runs as can open that file. Somebody who copies it still lacks the passwords, but treat a copy or a backup of the state folder as a secret, and encrypt one that leaves your house.

`vault-access.json` says who owns each Vault and which people and groups it is shared with, with no names in it, and which folders Hatchdoor cloned a repository into. `vaults-on-the-move.json` says where from and where to a Vault's folder is moving, and goes away once the old folder is gone. `removed-vaults.json` keeps what it takes to bring a removed Vault back, its Git token included, so only the user Hatchdoor runs as can open it, like `vaults.json`. The groups and who is in them are in `people.json`.

If `people.json`, `sign-ins.json`, `agent-keys.json` or `vault-access.json` is damaged or missing, Hatchdoor lets nobody in and says so in its log. It never starts over by itself, because then the next visitor could become the admin.

`activity.jsonl` in the same folder is the **activity record**. It gets one line for each of these, with the time, the person, the address and the browser:

- the setup is finished;
- somebody signs in;
- somebody adds an authenticator app at a sign-in, or moves their codes to a new phone;
- somebody changes their password;
- an admin adds a person, makes a new invite link, renames or removes someone, or decides who is an admin, with the name that person had then;
- somebody joins with an invite link;
- an admin makes or cancels a reset link, or removes somebody's code, with a list of the devices that signed out;
- somebody uses a reset link, with a list of the devices that signed out. When the command on the server made it, the line names the server as the one who did it, and the person it was for;
- an admin adds, renames or removes a group, or puts somebody in one or takes them out, with the name it had then. Somebody who is removed gets such a line for each group they were in;
- somebody renames a Vault, changes its settings, pauses it or resumes it, or asks for a recovery branch. For settings the line names the ones that changed, such as `repository_url`, and never what they are set to;
- an admin changes settings of the server, with the names of the settings and never their values. When a setting that you can also change on the **Settings** page was changed in the environment instead (`.env` or the Compose file), the next start writes the line and names the server as the one who did it;
- somebody adds a Vault or removes one, and an admin brings one back, deletes its files, takes it off the list or gives one to somebody else;
- a Vault is shared with somebody or with a group, what they can do with it changes, or that ends, also when the Vault is removed or given away or the person or the group is removed, with the Vault, the person or the group and what they could do before and after. An admin who gives themselves access is in it too;
- somebody leaves a Vault;
- somebody makes, changes or cancels an agent key, or an admin does it for them, with whose key it is, its name, and what it could do before and after. Removing a person cancels their keys, and taking the admin role away cancels their admin keys, and each gets such a line;
- somebody signs out other devices of theirs, with a list of those devices. A change of password or phone that signs them out lists them in its own line.

When an agent did it, the line names the person and the key.

**Sign out** on the device you are using is not in it, and neither are wrong guesses. Changes to notes are not in it either: those are in the history of a Vault with Git, with who made them (see [[How to set up a Git-backed Vault#Where each change came from]]). A Vault without Git keeps no record of who changed what.

Hatchdoor only ever adds to the record, and writes each entry to its log as well. An entry keeps the names of that day, and stays when the person, the Vault, the group or the key it names is gone. No page in the app and no agent tool shows the record in this version. To read it, open the file on the server.

### Changes sent from another website

A web page you visit must not be able to change your notes through the browser you are signed in with. Beside the cookie's own protection, Hatchdoor refuses a change (any request that is not a read) with `403` when the browser says that another website sent it:

- When the browser sends `Sec-Fetch-Site`, only `same-origin` and `none` pass.
- Otherwise, when it sends `Origin`, that must be the address the request was sent to, or **Public address** (`HATCHDOOR_PUBLIC_URL`).
- A request with neither header does not come from a web page. `curl` is one, and it still needs a sign-in.

If a proxy in front of Hatchdoor changes the `Host` header, set Public address, or your own changes can be refused. `/mcp` keeps its own Origin check, described below.

That check does not stop a website from showing Hatchdoor inside an invisible frame and lining its buttons up under something you think you are clicking (clickjacking): the clicks happen on Hatchdoor's own page. Every response therefore carries `X-Frame-Options: DENY` and `Content-Security-Policy: frame-ancestors 'none'`, and the browser refuses to draw Hatchdoor inside any other page. A side effect is that Hatchdoor cannot be embedded in a dashboard or a Home Assistant panel; see [[How to troubleshoot common problems#Hatchdoor won't show inside another page]].

### Behind a sign-in proxy

Hatchdoor marks each `401` it sends for want of a sign-in with `X-Hatchdoor-Auth: required`. A sign-in proxy in front of Hatchdoor, such as Cloudflare Access, may refuse a request before Hatchdoor sees it. The browser opens Hatchdoor's sign-in page only for a marked refusal, and otherwise sends you to sign in with the proxy. The two sign-ins stay separate locks: passing one does not open the other.

## Agent keys

An agent gets in with an **agent key**, which one person made for it and which works for that person alone. Hatchdoor shows the key once and keeps only a fingerprint of it, so nobody can read it again, not even an admin or somebody who copies the state folder. Every key starts with `hdk-`, so that a tool that looks for leaked secrets can recognise one.

**A key never does more than its person.** It has a level, **Read**, **Read and write**, **Manage** or **Admin**, and it reaches every Vault its person can reach or only the ones they picked. On each Vault the lower of the two counts, the key's level or the person's. Hatchdoor works that out again at every call, so a Vault that is no longer shared, a person who left a group and a person who was removed all count at the next one. A Vault the key does not reach is answered exactly like one that does not exist, in every tool.

**A key stops** when somebody cancels it, when its end date passes and when its person is removed. An admin key also stops, for good, when its person is no longer an admin. Its person or an admin can cancel it, without any code. A cancelled key cannot come back.

**Only two levels reach past notes.** At **Read** and **Read and write** a key does nothing but read and change notes. At **Manage** it also does an owner's work on the Vaults its person owns, and adds Vaults in their home folder. An **admin key** does an admin's work: people who are not admins, their ways in and their keys, the groups, every Vault, and the ordinary settings. It cannot open Settings or anybody's own page in the web app. An agent types no code from a phone, because its key is its proof. That is why only an admin makes an admin key, for an agent of their own, after typing their code, and why it lasts a year at most.

**What no key does, an admin key included.** An agent can be tricked by what it reads, so these take a person in the web app:

- make somebody an admin, take the role away or remove an admin;
- change how an admin signs in, their reset link and their codes included;
- make or change an admin key, or any key of an admin. An admin key cannot make itself last longer either;
- delete the files of a removed Vault, or take one off that list;
- connect a folder outside the Vault mount, or list the folders of the server. A Vault an admin once connected from outside it and then removed is the exception: an admin key can bring that one back;
- change the settings that protect the server: the two switches below, the public address, the list of allowed origins and the usage report.

An admin key does not read every Vault. It can share one with its own admin and read it then. The owner sees that in the Vault's list, and it gets a line in the activity record.

Two switches in **Agent access (MCP)** count for every key at once. Changing either asks an admin for the code from their phone:

- **Let assistants connect (MCP)** (`HATCHDOOR_MCP_ENABLED`): off on a fresh install. While it is off no key works, and `/mcp` returns `404`, as if the endpoint did not exist.
- **Let assistants change notes** (`HATCHDOOR_MCP_WRITE_ENABLED`): on on a fresh install, where each key's own level decides. Off, every key only reads, whatever its level. [[MCP tools reference]] lists the tools each level allows.

The two leave the keys as they are, so turning one on again gives everyone back what they had.

The shared MCP password of 2.x (`HATCHDOOR_MCP_BEARER_TOKEN`) opens nothing any more, and a value that is still set does nothing.

MCP also checks the request's `Origin` header against an allow-list (`HATCHDOOR_MCP_ALLOWED_ORIGINS`) as a defense against DNS-rebinding attacks, and validates the `MCP-Protocol-Version` header. Neither is a secret. Both run before Hatchdoor looks at the key, on every request.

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

## Git HTTPS credentials

Each Vault's remote can have an HTTPS token that Hatchdoor signs in with when it fetches or pushes. The token is write-only: once saved, no read returns it, and Hatchdoor's own debug output hides it. An edit to a Vault says `keep`, `remove` or `replace` for the credential, so a stored token never has to be sent back to you and resent to survive the edit. [[HTTP API reference]] has the request shape.

This token signs Hatchdoor in to the remote. It signs nobody in to Hatchdoor, and plays no part in the sign-in and agent key checks above. Whoever holds it can do what the remote allows that token, and nothing in Hatchdoor.

## What's open without signing in

`/health`, `/ready`, and `/api/startup-status` never need a sign-in or a token. They are liveness and readiness probes for tools that have neither, such as a container orchestrator or a load balancer. They report whether the process is up and how indexing stands, never Vault content.

The manual is open too. Every instance serves this manual as plain Markdown at `/docs/<page>.md`, with an index at `/docs/index.md`, a word search at `/docs/search`, and an `llms.txt` list of pages, so an agent can read it with an ordinary web fetch. These addresses serve only the manual built into the running version. They never serve Vault content, Vault names or paths, settings or tokens, and you cannot turn them off. A page of the manual can be marked private: such a page answers only somebody who is signed in, and never shows up in `llms.txt`, the index or search for anyone else. This is how a page that names the running version stays off the open addresses.

The page and the routes for signing in are open as well, since they are how you come to have a sign-in. They say whether this Hatchdoor is set up, and nothing else about it.

## An external search model

Off by default. When `.env` names an external search model (`HATCHDOOR_SEARCH_MODEL_URL`), Hatchdoor sends every piece of every note it indexes, and every search by meaning, to that address, with the key from `HATCHDOOR_SEARCH_MODEL_API_KEY` if one is set. That server can be another machine or a paid service, and Hatchdoor has no say in what it keeps. Hatchdoor logs a line naming the address at every start, and **Settings** shows it. The key is never shown, logged or stored with the index. `/api/startup-status`, which needs no token, says only that an external search model is being reached, never its address or name. See [[Settings and environment variables reference#External search model (environment-only)]].

## The update check

With **Tell me about new releases** on, Hatchdoor sends one request a day to GitHub's public Hatchdoor release list, carrying your IP address and the user-agent `Hatchdoor`, nothing else; it is off by default (see [[How to upgrade Hatchdoor#Hear about new releases]]).

## The usage report

The usage report is telemetry, and it is off unless you turn it on. With **Send a usage report** on, Hatchdoor sends one small report a day to `https://telemetry-hatchdoor.battercloud.cc`, a collector run by Hatchdoor's maintainer. The report says what the install runs on and which parts of Hatchdoor it uses, as fixed words, yes or no answers and ranges, with a random install ID. It carries nothing about your notes, your Vaults' names, your machine or any token. [[Usage report reference]] lists every field, and Settings shows the exact report before you decide.

The first request goes within a minute of turning the report on. After that Hatchdoor makes at most one successful request in any 24 hours, and tries again an hour after one that failed. Each is a single `POST` that carries your IP address, the user-agent `Hatchdoor` and the report, and Hatchdoor uses nothing from the answer beyond whether the report got through. While the report is off, and in a public demo, no request is made at all.

## Demo mode's narrower rule

A public, read-only demo (`HATCHDOOR_DEMO_MODE=true`) changes these rules, and not in the same way everywhere:

- Settings and model setup do not exist: their routes answer `404`.
- Vault reads are public and need no token, which is the point of a demo.
- Vault write and Vault control routes exist and answer `403 demo_read_only`.
- The page the browser loads carries a link preview, so a demo link shared in a chat app shows a title, a short description and a picture. A note's link previews that note's title and opening words, and only for a note the demo already serves to anyone: a missing note, a disabled Vault or a note on a demoted layer previews as Hatchdoor itself. The picture and the page's own address appear only when **Public address** (`HATCHDOOR_PUBLIC_URL`) is set, because Hatchdoor never builds them from the `Host` or forwarded headers a request carries.

- A demo can count its visits with Umami, when both `HATCHDOOR_DEMO_UMAMI_SCRIPT` and `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID` are set. The app then loads that one script on every page, so visitors' browsers contact the Umami server the operator named. It sets no cookie and asks for no consent.

Outside demo mode none of this applies, and the Umami settings are ignored, so a regular install never makes a visitor's browser contact an outside service. The page is sent before any token is checked, so it stays the same file for every address and names no note.

Demo mode and MCP cannot run together: Hatchdoor refuses to start with both `HATCHDOOR_DEMO_MODE=true` and `HATCHDOOR_MCP_ENABLED=true`. A demo has nobody to make an agent key.

---

Related: [[Connect your agent]] · [[HTTP API reference]] · [[MCP tools reference]]
