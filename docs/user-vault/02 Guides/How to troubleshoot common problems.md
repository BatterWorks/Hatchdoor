---
tags: [type/how-to, topic/troubleshooting]
---

# How to troubleshoot common problems

Find what you are seeing in the list below and jump to its section. Each section says what is going on, then how to fix it. Your notes are plain files in a folder. Read the reported error before changing files or permissions.

- Hatchdoor stops right after starting, or the container keeps restarting: [[#Hatchdoor won't start]]
- The browser says "Vaults Unavailable": [[#The workspace says "Vaults Unavailable"]]
- The browser says "This Hatchdoor isn't set up yet", or your setup link no longer works: [[#This Hatchdoor isn't set up yet]]
- The browser asks for a sign-in name and a password, and yours don't work: [[#You cannot sign in]]
- You forgot your password or lost the phone with your codes: [[How to get back in when you are locked out]]
- You signed in at Pocket ID, Authelia or another sign-in service, and Hatchdoor does not let you in: [[#The sign-in service does not let you in]]
- The browser says "Nobody can sign in right now": [[#Nobody can sign in right now]]
- The browser says "Too many wrong tries": [[#Too many wrong tries]]
- The browser says "Hatchdoor won't sign you in here", or your agent is told that Hatchdoor needs HTTPS: [[#Hatchdoor won't sign you in here]]
- The browser says "Sign-in may be required": [[#Sign-in may be required]]
- Your agent cannot connect, or gets "not found", "unauthorized" or "forbidden": [[#An agent can't connect over MCP]]
- Your agent cannot download or upload a file: [[#An agent can't download or upload a file]]
- The search model will not download: [[#Model download is stuck or failed]]
- You set an external search model and Hatchdoor waits for it, or search by meaning says it is unavailable: [[#The external search model can't be reached]]
- Notes are missing, or not showing up in the sidebar or in search: [[#Notes are missing or not showing up]]
- A Vault shows an error, says "waiting", or never finishes indexing: [[#A Vault won't index or stays in a bad state]]
- "Permission denied", or you can read notes but not edit them: [[#Permission denied reading or writing the Vault]]
- A note will not save, or your agent reports `write_failed`: [[#A write fails for some other reason]]
- Creating a note works but editing one fails, on Hatchdoor before 2.7.0: [[#Editing a note fails but creating one works]]
- Git sync fails, or reports a conflict: [[#Git sync is failing]]
- A Vault seems to have stopped syncing: [[#"Is this Vault still syncing on schedule?"]]
- Search finds nothing, or the wrong notes: [[#Search returns nothing, or not what you expected]]
- A saved query shows a message instead of a table: [[#A saved query shows a message instead of a table]]
- Hatchdoor shows an empty box or an error inside a dashboard or a Home Assistant panel: [[#Hatchdoor won't show inside another page]]
- On an iPhone, the top of the app is blurred: [[#The top of the app is blurred on an iPhone]]

## Hatchdoor won't start

The log says why it stopped. Read its last lines with `docker compose logs`.

If the log says `could not write` or `Permission denied` about a file in `/data/state`, Hatchdoor's user `65532` cannot write to its state folder. Give it that folder, as step 3 of [[Install Hatchdoor with Docker Compose]] shows.

If the log names `HATCHDOOR_TRUSTED_PROXY`, `HATCHDOOR_HTTPS_ONLY`, `HATCHDOOR_SIGN_IN_DAYS` or `HATCHDOOR_SECOND_STEP`, that line in `.env` cannot be used. The first takes one IP address or one range, such as `172.18.0.0/16`, and no host name. The second takes `true` or `false`, the third a whole number from 1 to 30, and the last `everyone` or `admins`.

If the log names a setting that starts with `HATCHDOOR_SIGN_IN_SERVICE_`, the sign-in service in `.env` cannot be used. The address, the client ID and the client secret go together, the address starts with `https://`, and the name and the words need those three. The message says which one is wrong, and never repeats a secret. See [[Settings and environment variables reference#The outside sign-in service]].

If the log says that a demo cannot start, or names `HATCHDOOR_DEMO_MODE` or `HATCHDOOR_DEMO_PERSON`, see [[The security model#When a demo does not start]]. Take out `HATCHDOOR_DEMO_MODE` if this server is not meant to be open to everyone.

If the log names `HATCHDOOR_SEARCH_MODEL_URL` or `HATCHDOOR_SEARCH_MODEL_NAME`, the external search model settings in `.env` cannot be used: one is set without the other, the address does not start with `http://` or `https://`, or it carries a user name and password. The message says which. Fix the line it names, or remove both to use the built-in search model. See [[Settings and environment variables reference#External search model (environment-only)]].

If the log says `This install still has the single-Vault setup of Hatchdoor 2.4.x or earlier`, the install is too old to upgrade straight to this version. Hatchdoor stops rather than open on an empty screen that would look like lost notes. Nothing was changed. Fix: run a 2.5.0 to 2.7.x image once, which moves your Vault into the Vault list, then upgrade to this version again. If you ran a later version before and lost the state folder, move the old `settings.json` aside instead and start again. It is in `data/cache`, or where `HATCHDOOR_SETTINGS_FILE` says.

## The workspace says "Vaults Unavailable"

The browser could not get the list of Vaults from the server: it is offline, the server is restarting, or a proxy in front of it answered with an error such as `502`. Your Vaults and notes are untouched. The app does not know about them yet, which is why it shows this and not the "No Vaults Yet" screen. The note you had open is kept and comes back once the list loads. While the server stays unreachable, note counts in the sidebar and on a Vault's Settings page read `–`, meaning not known, and never `0`.

Fix: check that Hatchdoor is running (`docker compose ps`) and reachable from this device, then press **Try again**. The app also recovers by itself when its live connection to the server comes back.

When the server goes away while the app is open, what is already on screen stays. The sidebar, a note, Statistics or the graph opened after that says **Could not reach the Hatchdoor server** and offers **Try again**. Settings says that its settings could not be loaded, and **Changed on disk** says that it could not check for changed notes. Nothing is lost: press **Try again** once the server is back.

## This Hatchdoor isn't set up yet

Nobody has chosen a sign-in name and a password on this Hatchdoor yet. The person who runs the server goes first, with a setup link. It is in the file `data/state/setup-link.txt` next to `compose.yaml`, or in `setup-link-fresh.txt` beside it when somebody made a fresh one. [[Install Hatchdoor with Docker Compose#Open the setup link]] shows how to read and open it.

"This setup link no longer works" means that the link was used already, is more than 24 hours old, or was replaced by a newer one. If you finished the setup, open Hatchdoor at its normal address and sign in. If nobody did, [[Install Hatchdoor with Docker Compose#Make a fresh setup link|make a fresh link]].

If you did set Hatchdoor up and it now says it isn't, it is not looking at the state folder it used before. Check that `HOST_STATE_PATH` in `.env` and the `volumes` lines in `compose.yaml` still name that folder.

## "This invite no longer works"

An invite link works once, for 7 days, and only the newest one works. If you already chose your password with it, open Hatchdoor at its normal address and sign in. Otherwise ask the admin who sent it for a new one. [[How to add people and choose admins#"This invite no longer works"|Admins make one]] on your page in **Settings** → **People and groups**.

## "This reset link no longer works"

A reset link works once, for 24 hours, and only the newest one works. Ask for a new one, or see [[How to get back in when you are locked out]].

## You cannot sign in

**"That sign-in name and password don't go together."** One of the two is wrong, and Hatchdoor does not say which, so that nobody can use the page to find out who has an account. Check for a typing mistake: **Show** in the password field shows what you typed. Capital letters count in the password and not in the sign-in name.

**"That code isn't right, or it just changed."** The app shows a new code every 30 seconds. Type the one it shows now, and check that it is the one for Hatchdoor and for this sign-in name. If every code is refused, a clock is wrong: the code depends on the time, and Hatchdoor accepts at most half a minute of difference. Let your phone set its time by itself, and check the time on the server with `date -u`.

**"That code was used already."** Each code works once. Wait for the app to show the next one.

**You are asked to add a code from your phone.** Everyone needs one, and you have none yet. Follow the three steps on the page: open an authenticator app, scan the square code or paste the key, and type the six digits. Nothing in Hatchdoor opens before that works.

**"Open my authenticator app" opens another app than yours.** The phone chooses the app, and Hatchdoor cannot change that. An iPhone opens Apple's Passwords app until you choose another one in the iPhone's **Settings** → **General** → **AutoFill & Passwords** → **Set Up Codes In**. If your app is not in that list, press **Copy** next to the key on the page and paste it in your app, in the field for a one-time code.

**You lost the phone with your codes.** Restore them from the authenticator app's own backup, or have an admin remove your code so that you can add a new phone. [[How to get back in when you are locked out#You lost your phone]] says how, also when there is no admin to ask.

**Your password is not an agent key.** An agent key connects an agent. It does not open the browser.

**You have a new phone.** While the old one still shows codes, or a browser is still signed in and you can type one last code, move them in **Settings** → **Your sign-in and agent keys** → **How you sign in** → **New phone**.

**You forgot your password.** Ask an admin for a reset link. If you are the only admin, a command on the server prints one. See [[How to get back in when you are locked out]].

**You were signed out, and you did not do it.** You, or somebody who knows your password and has a code of yours, may have used **Sign out everywhere else** or changed your password on another device. Sign in again and look at **Settings** → **Your sign-in and agent keys** → **Where you are signed in**. Sign out what you do not know, and change your password.

**You are asked to sign in again and again.** Tick **Keep me signed in on this device** to stay signed in for 30 days, or fewer when an admin chose so. Without it, a sign-in ends when you close the browser, or after a day without use. If you were writing when it ended, Hatchdoor hides the note and asks for your password and a code. What you typed stays on this device and is there again once you are back in. A browser that refuses cookies cannot stay signed in at all. Two Hatchdoors on one computer do not sign each other out, unless one was started from a copy of the other's state folder.

## The sign-in service does not let you in

"Pocket ID" stands here for whatever your service is called.

**"Nobody has added you here yet."** Pocket ID knows you, and that account belongs to nobody on this Hatchdoor. If you have a password here, sign in with it and [[How to connect a sign-in service#Connect your own account|connect the account]] on your own page. Otherwise ask an admin to add you. If you have more than one account there, **Try another Pocket ID account** lets you pick the other one.

**"Pocket ID doesn't accept sign-ins from this Hatchdoor's address yet."** You opened Hatchdoor at an address that starts with `http://`, and the service does not send people back to one. [[How to connect a sign-in service#Pocket ID and a plain home address]] has two ways out.

**The service itself shows an error, and you never come back.** It does not know the address you opened Hatchdoor at. Add that address, ending in `/auth/callback`, on the app's page at the service.

**"Pocket ID didn't sign you in."** You turned back there, or the service does not let you use this app. Hatchdoor's log has the reason the service gave. In Pocket ID, look at which groups may use the app.

**"Hatchdoor can't reach Pocket ID right now."** The server itself has to reach the service, and not only your browser. Check that the service runs. Inside Docker its name can lead somewhere else than on your computer. Until it is back, use your password. If you have none, see [[How to get back in when you are locked out#You only sign in through a service, and it is down]].

**"Pocket ID gave an answer Hatchdoor can't use."** The log says what was wrong with it. The usual causes are a client secret that was changed at the service, and a clock on one of the two servers that is more than a minute off. If the service has a certificate from an authority of your own, see [[Settings and environment variables reference#HTTPS certificates]].

**"That took too long, or it began in another window."** You have ten minutes to sign in at the service, in the browser and at the address where you started. Try again. If you start at one address of Hatchdoor and the service sends you back to another, it never works: add the return address of the first one at the service.

**"That Pocket ID account already belongs to someone here."** You are signed in at the service with somebody else's account. Select **Go to Pocket ID** again: this time it lets you pick another account, so pick your own.

**Hatchdoor goes to Pocket ID before you can type a password.** An admin turned on **Go straight to Pocket ID**. The password box is at `/sign-in` behind the address of your Hatchdoor.

**"That isn't the Pocket ID account you sign in with here, so it doesn't show that it's you."** Hatchdoor wanted to see that it is you before a change, and you signed in at the service as somebody else. Sign out there and try again with the account that is connected to you.

**"Pocket ID didn't say that you signed in just now, so it doesn't show that it's you."** Before some changes, Hatchdoor asks the service to have you sign in once more, and this service let you through without it, or did not say when you signed in. Try again. If it keeps happening, ask an admin for a [[How to get back in when you are locked out#You forgot your password|reset link]]: with a password you can make the change.

**"Pocket ID didn't say that you used a passkey, or a password and a code, so it doesn't show that it's you."** You have to give a second step on this Hatchdoor, so the sign-in that proves it is you needs one too. Sign in at the service with a passkey, or with a password and a code.

**You signed out at Pocket ID and are still signed in here.** The service has to have Hatchdoor's sign-out address, and has to be able to reach it from where it runs. When Hatchdoor could not reach the service to check a message, or the message did not hold, its log says so. A sign-in that you made with a password, or at the service in another browser, goes on either way. See [[How to connect a sign-in service#Sign out there, and you are signed out here]].

**You are asked for a code from your phone all the same.** The service did not say that you used a passkey or a second step. [[How to connect a sign-in service#When Hatchdoor still asks for a code]] says what it has to say, and how to have Keycloak say it.

## Nobody can sign in right now

Hatchdoor could not read the files that say who can sign in, `people.json` and `sign-ins.json` in its state folder. It leaves them as they are and lets nobody in, rather than start over and let the next visitor become the admin. Your notes are not affected.

The log has a line that starts `Nobody can sign in:` and names the file, what is wrong with it and the copies Hatchdoor saved before an update. A copy from 2.x has no people in it, so it only helps you [[How to upgrade Hatchdoor#Go back from 3.0 to 2.x|go back to 2.x]]. Fix: stop Hatchdoor, put that file back from a backup of the state folder, and start it again. [[How to get back in when you are locked out#A damaged file stops everyone]] has the steps. An older copy also brings back the people, passwords and agent keys of that day, and [[Understand where your data lives#Put a backup back]] says what to check afterwards.

## Too many wrong tries

There were ten wrong passwords, codes, links or agent keys from your address within half an hour, or somebody is guessing at your sign-in name from many places. Wait until the button counts down, at most 30 seconds, and try again. The wait goes away by itself. If it keeps coming back on a new device while you type everything right, somebody keeps guessing at your name: use a browser you signed in with before, or ask an admin for a [[How to get back in when you are locked out|reset link]]. [[The security model#Wrong guesses]] has the whole rule.

If you did not make those mistakes, somebody or something at the same address did. An old agent key in a script counts once and is not the cause. Behind a proxy that Hatchdoor does not know, everybody has the same address: [[Install Hatchdoor with Docker Compose#Behind a reverse proxy|name the proxy]], and each visitor gets a count of their own. The log has [[The security model#Security lines in the log|a line for each wrong guess]], with its address.

## Hatchdoor won't sign you in here

You reached Hatchdoor over plain HTTP, from outside its home network or while "HTTPS only" is on. Anybody between you and the server could read your password, so Hatchdoor asks for none. An agent gets `403` and "This Hatchdoor needs HTTPS".

- If you have an address that starts with `https://`, use that one.
- If you run the server, put HTTPS in front of it: [[How to put Hatchdoor on the internet]]. Over a VPN such as Tailscale, plain HTTP works too, unless "HTTPS only" is on.
- If you did use `https://`, Hatchdoor does not know about it. Name your proxy, in **Settings** → **Security** → **How people reach this server** when you can get in from home, or with `HATCHDOOR_TRUSTED_PROXY` in `.env`. Then check that the proxy sends `X-Forwarded-Proto`.
- If you are at home, either "HTTPS only" is on, and [[How to get back in when you are locked out#Hatchdoor refuses your address|a line in `.env` turns it off]], or your network uses addresses that are not [[The security model#Where a visitor comes from|home addresses]].

The log has a line with `event=plain_http_refused` and the address that Hatchdoor saw.

## Sign-in may be required

Something in front of Hatchdoor refused the browser's request, and it was not Hatchdoor. It is usually a sign-in proxy such as Cloudflare Access whose session has ended. Hatchdoor already sent the browser to that proxy once to sign in again, and the proxy still refused.

Choose **Try sign-in again** to go back to the proxy's sign-in page. It brings you back to the same address once you are signed in. If you have an unsaved edit, Hatchdoor asks first rather than leaving the page on its own.

If the message keeps coming back after you sign in, the proxy is refusing requests it should let through. Check its access rules and its session. Also check that it passes Hatchdoor's `X-Hatchdoor-Auth` response header on unchanged: Hatchdoor marks its own refusals with it, and a refusal without it looks like the proxy's. **Sign in to Hatchdoor** opens Hatchdoor's own sign-in page in the meantime.

## An agent can't connect over MCP

First check that agent access is on in **Settings** → **Agent access (MCP)**, which an admin decides, and that the agent uses an agent key, not the password you sign in with. If it still fails, the error the agent reports tells you which of these it is:

- **`404 Not Found` on `/mcp`, with an empty body**: MCP is disabled. Turn on **Let assistants connect (MCP)** in **Settings** → **Agent access (MCP)**. Read the body before acting on a `404`: an empty body means this, and a body with text means the next entry.
- **`404 Not Found` whose body reads `Not Found: Session not found`**: MCP is on and the client got in, but the session it is quoting doesn't exist. Either it was never issued, it was issued before Hatchdoor last restarted, or it closed after five minutes with no request. The remedy belongs to the client: it has to run `initialize` again and use the session that comes back. If the agent connects through `mcp-remote` and, after a pause, only some of the calls it sends together fail this way, update `mcp-remote` to 0.20.1 or later. Older versions repeat only the first call after a session closes. If you cannot update, add `--keep-alive` to its arguments, which stops the session from going quiet. The calls that failed never ran, so it is safe to send them again.
- **`400 Bad Request`, "Bad Request: Session ID is required"**: the client sent an ordinary call with no session. The remedy is the one above: run `initialize` again.
- **`401`, JSON-RPC error `-32001`, "Missing or unknown agent key"**: the client sends no `Authorization: Bearer <key>` header, or the key in it does not work. Look at **Settings** → **Your sign-in and agent keys** → **Agent keys**. A key that is not in the list was cancelled, and one marked as ended is past its end date. Make a new key and paste it into the client, since Hatchdoor cannot show an old one again. The MCP password of Hatchdoor 2.x is refused the same way on an install that did not come from 2.x, or once its key was cancelled.
- **`401`, "The shared token from Hatchdoor 2.x stopped working on" a date**: the agent still uses the MCP password from before the update, and its 30 days are over. [[How to upgrade Hatchdoor#Give each agent its own key|Give the agent a key of its own]]. Nothing makes the old one work again.
- **`429`, "Unknown agent key, after too many wrong tries from this address"**: something at the agent's address sent ten different wrong agent keys, links, passwords or codes within half an hour, and this key is wrong too. A key made in Hatchdoor that works never waits. The shared token from 2.x can: at an address it has not come from since the last restart, it waits with the wrong tries of others there. Fix the key first, as above.
- **`403`, "This Hatchdoor needs HTTPS from outside its home network" or "from everywhere"**: the agent uses an `http://` address. See [[#Hatchdoor won't sign you in here]].
- **`403`, "This Hatchdoor is a public demo right now, so no agent key works here"**: the server runs with `HATCHDOOR_DEMO_MODE=true`. The key works again once whoever runs the server takes that line out of `.env` and restarts. See [[The security model#A public demo]].
- **A write tool, such as `create_note`, returns "MCP write tools are disabled by HATCHDOOR_MCP_WRITE_ENABLED"**: MCP is connected and reading fine, but **Let assistants change notes** is off, so every key only reads. An admin turns it on in **Agent access (MCP)**.
- **`vault_access_too_low`, "This agent key has read, and that needs read and write"**: the key's level is too low for what the agent tried. Raise it under **Agent keys** on your own page. When the message says that its person has only read, the Vault is shared with you to read, and its owner decides. When it needs manage and its person does not own the Vault, ask the owner or an admin. When it needs admin, only an admin key does it.
- **`vault_not_found` for a Vault you know**: the key does not reach it. You picked other Vaults for that key, or the Vault is no longer shared with you.

Two more are less common. **`403 Forbidden`, "Forbidden MCP origin"**: the request carried an `Origin` header that is not on the allow-list (`HATCHDOOR_MCP_ALLOWED_ORIGINS`). This normally affects a browser-based MCP client and not a command-line agent. **`429 Too Many Requests` on `initialize`**: the agent key already holds 32 open sessions, or opened 60 in the last minute. Something is reconnecting in a loop, or many agents share the key. Sessions free up as their agents close them or go quiet for five minutes; the `Retry-After` header says when to try again.

> [!note]
> MCP sessions are held in memory only, so restarting Hatchdoor ends every one of them. A client holding a session finds out on its next call, as the `Session not found` or the `400` above, and has to re-initialize. No Hatchdoor setting keeps sessions across a restart, so restart or reconnect a client that keeps retrying the same failing call. Clients that use no session are unaffected.

## An agent can't download or upload a file

Agents move files through short-lived links that `get_attachment` and `create_upload_link` hand out. A link answers `403` with a `code` that says what went wrong:

- **`transfer_link_expired`**: the link is more than five minutes old. Ask for a new one.
- **`transfer_link_invalid`**: the link was used for a different file, or since it was issued Hatchdoor restarted, or the agent key behind it was cancelled or ended. Ask for a new one.
- **`transfer_link_spent`**: an upload link was already used. Each works once.
- **`mcp_disabled`** or **`mcp_write_disabled`**: MCP, or **Let assistants change notes**, is off.

If the agent cannot reach the link's address at all, or a download saves a small HTML page instead of the file, the link probably starts with `http://` while the agent reached Hatchdoor over HTTPS. Make the proxy send `X-Forwarded-Proto` and `X-Forwarded-Host` (see [[Install Hatchdoor with Docker Compose]]), or set **Public address** in **Settings** → **Agent access (MCP)** to the address agents use. A download over `HATCHDOOR_MCP_MAX_BASE64_BYTES` answers `413`; raise that limit in **Settings** → **Uploads**.

## Model download is stuck or failed

The model downloads from Hugging Face, so this is almost always a network problem between the computer running Hatchdoor and huggingface.co. In the browser, the search panel shows **Could Not Load** with the reason, such as a fetch error for one model file, and a **Retry setup** button. Fix whatever blocked the download, then press **Retry setup**. While Keyword results are on screen, that block shrinks to one line saying the search model could not be loaded, with no button. Clear the search box or switch **Mode** to **Semantic** to get the block and **Retry setup** back.

An agent sees the same through `get_model_setup_status`. On an instance whose model was already chosen, its other tools answer that setup failed and ask for **Retry setup** in the web app, which keeps that model, and an agent that connects then reads the same in its opening instructions. `GET /api/startup-status` reports `"failed"` with the same message. `POST /api/model/retry` starts the download again.

A download that stops receiving data, as behind a Wi-Fi login page, a dropped connection or a proxy that hangs, is stopped after 60 seconds, and one still running after two hours is stopped too. The reason then says the download stalled or did not finish in time. **Retry setup** continues from the files already fetched, so a slow connection gets there in a few tries. While a download is moving, `GET /api/startup-status` shows `"step": "download"` with the bytes so far, and `"step": "load"` once the files are in and the model is loading, which can take many minutes on a slow disk.

If pressing **Accept terms and set up Gemma**, **Use Nomic instead** or **Retry setup** shows a red message instead of starting the download, the message says why. "Model setup could not be started." usually means the models folder is full or read-only, and the log has the exact error. "Could not reach Hatchdoor" means the request never arrived: check the connection, then press the button again.

Before every load, Hatchdoor checks each model file against a fingerprint it ships with. A file that does not match, because a sync tool, a restore or a hand edit changed it, is deleted and downloaded again. A models folder that was damaged therefore shows up as a download, and as a failed setup if Hugging Face cannot be reached.

Two related, more specific errors:

- **`409`, "Gemma terms must be accepted or declined first."**: you tried to retry before choosing a model at all. Accept or decline Gemma first.
- **`409`, "The running search model cannot be changed until Hatchdoor restarts."`**: a model is already active, and Hatchdoor cannot switch models while it runs. Restart the instance if you need a different model. With an external search model set in `.env`, Accept, Decline and **Retry setup** always answer this: the model comes from `.env`, not from a choice.

## The external search model can't be reached

This applies only when `HATCHDOOR_SEARCH_MODEL_URL` is set in `.env`. Hatchdoor then sends every note and search to that server, so search by meaning needs it to be up.

- **On the first start with that model**, or after changing its address, name or prefixes, Hatchdoor waits at the setup screen saying **Connecting**. It tries again every 10 seconds, so nothing needs restarting once the server answers. The setup screen and `GET /api/startup-status` need no sign-in, so they do not say why it waits; the log does, and so does `get_model_setup_status` under `external_search_model.waiting_because`: "Can't reach the search model at http://…", or the server's own answer (`HTTP 401` for a wrong key, `HTTP 404` for a wrong model name or a wrong address).
- **On a later start**, Hatchdoor gives the server 5 seconds to answer, then opens without it: browsing and Keyword search work while the server is down.
- **While running**, a search by meaning answers `search_unavailable`, naming the address, and Keyword search keeps answering. A Vault being indexed stops embedding, publishes nothing half-built, and tries again on its own every few minutes for as long as the server stays down; the Vault keeps answering from its previous index meanwhile. A wrong key, model name or address stops indexing the same way, but retries only a few times: fix the setting and restart. A single note the server refuses on its own (too long, say) is skipped and tried again at the next index, as with a built-in model.

Fix: check that the server is running and that the computer running Hatchdoor can reach it. Inside Docker, `localhost` is the Hatchdoor container itself, not your computer: see the address row in [[Settings and environment variables reference#External search model (environment-only)]]. Hatchdoor never falls back to a built-in model on its own. To go back to one, remove the `HATCHDOOR_SEARCH_MODEL_*` lines from `.env` and restart; every Vault's index is then rebuilt.

If search works but finds poor matches, the model's quality is the likely cause: Hatchdoor has not tested it. Check that the query and document prefixes match what the model's documentation asks for, and note that a server that changes the model behind the same name is not detected unless the vector size changes. A change of size makes search by meaning fail until the next start, which notices it and rebuilds every index. After a change of the same size, use **Rebuild index** on each Vault.

## Notes are missing or not showing up

Work down this list. Most of the time it is one of the first three.

- **The Vault is not shared with you.** You see only your own Vaults and the ones shared with you, also as an admin. Ask its owner or an admin. An admin finds it in **Settings**, behind **Show more you can't read**. See [[How to share a Vault]].
- **The Vault is paused.** A paused Vault disappears from the sidebar and search but keeps all its notes. Look for it in **Settings**, where its owner or an admin can resume it. See [[How to manage multiple Vaults#Pause and resume a Vault]].
- **The Vault is still indexing.** A newly added Vault, or one with many new notes, takes a while to read. Notes appear in the sidebar first, and search by meaning catches up after. See the next section.
- **The file is not a note.** Only files ending in `.md` are notes, in any case, so `Report.MD` counts. Hidden folders such as `.git`, `.obsidian`, `.trash` and `.hatchdoor-trash` are left out, as is anything matching the Vault's **Ignore these files and folders** setting. When a folder holds both `Report.md` and `Report.MD`, only `Report.md` is listed.
- **Hatchdoor may not open its folder, or its name is not valid UTF-8.** A folder Hatchdoor's user has no permission to read is skipped, and so is a file or folder whose name is not valid UTF-8 text, such as one copied from an old system in another encoding. The server log names each one with `Skipping`. Give Hatchdoor's user read access to the folder, or rename the file. A note whose *contents* are not UTF-8 is still listed and found by search, but opening it answers `note_unreadable`: re-save it as UTF-8.
- **The note is larger than 8 MiB.** Hatchdoor lists it but will not open or edit it, nor read it for search: an agent's `get_note` is refused with `note_too_large`, an edit, move or delete with `invalid_write_input`, and the server log names the note each time it indexes. Split it into smaller notes in another editor, or move or delete it from your file manager.
- **The note is in a layer.** A folder with a `.hatchdoor-layer` file in it is left out of ordinary search on purpose. Its notes still appear in the sidebar. See [[The layer system]].
- **The note is in a folder Hatchdoor cannot see.** Hatchdoor only sees the folders shared with it at install time. See [[Connect your first Vault#Add a folder Hatchdoor cannot see yet]].
- **You edited it outside Hatchdoor a moment ago.** An edit made in another app can take a few seconds to show up, or about a minute when your notes are in a Windows folder used through Docker Desktop.

## A Vault won't index or stays in a bad state

A Vault's page in **Settings** says in words what is wrong and, where something can be done, offers **Try again**. Start there. An agent reads the same information from `list_vaults`.

Behind those words, Hatchdoor tracks five separate signals for each Vault and no single "healthy" flag, so a Vault can be broken in one way and work in every other:

| Signal | Values | What it means |
| --- | --- | --- |
| `activation` | `active`, `disabled`, `unavailable` | Whether the Vault is running at all |
| `local_content` | `read_write`, `read_only`, `unavailable` | Whether Hatchdoor can read, and write, the notes folder |
| `search` | `unavailable`, `indexing`, `browsable`, `ready`, `stale` | Whether reading and searching work right now |
| `git` | `disabled`, `pending`, `ready`, `unavailable` | Whether Git sync works, for a Git-backed Vault |
| `watcher` | `running`, `disabled`, `unavailable` | Whether Hatchdoor notices files changed outside it |

These are normal, not faults:

- `browsable` in place of `ready` right after adding a Vault means Hatchdoor has read the notes but has not finished preparing search by meaning. That happens once, on the Vault's first index. Restarting Hatchdoor meanwhile loses no work: the next pass picks up where it stopped.
- `stale` means notes changed and Hatchdoor has not finished re-reading them. Give it a moment.
- **waiting** in the sidebar (`index_turn: waiting`) means the Vault is queued behind another one. Vaults index one at a time, and a long first index pauses every five minutes or so to let a waiting Vault through. It resumes from where it stopped.

Anything reporting `unavailable` carries a matching error field (`activation_error`, `search_error`, `git_error` or `watcher_error`) with an error code and a message. Read it before guessing at a cause. [[Vault lifecycle states]] explains every value in depth.

If the error names a damaged SQLite cache, Hatchdoor quarantines it and rebuilds every active Vault from Markdown automatically, without changing the note files. `cache_rebuilding` means that rebuild has been queued; `cache_recovery_failed` means recovery itself failed and is being retried. Check the message for a permissions or disk-space problem. The quarantined files stay beside the cache with `.corrupt-...` in their names.

## Permission denied reading or writing the Vault

Hatchdoor runs as its own restricted user, number `65532`, not as you. Your notes folder has to be readable by that user, and writable too if you want to edit notes in the browser or let an agent change them. A folder only your own account can open shows up as this error.

In detail: `local_content` reports `unavailable` with an error code of `vault_path_unreadable` or `vault_path_unavailable`, and the message includes the system's own error, such as `Permission denied (os error 13)`. Give user `65532` access to the folder, for example with `chown` or `chmod` on Linux, as in step 3 of [[Install Hatchdoor with Docker Compose]], then press **Try again** on the Vault's page. If you don't, Hatchdoor looks at the folder again by itself within a minute.

If the Vault's page says **Hatchdoor can't find this Vault's folder** and names the folder, Hatchdoor cannot get to it from inside the container. An agent reads the exact reason in the message. `Permission denied (os error 13)` means that user `65532` may not open a folder above it: give that folder access the same way. `No such file or directory (os error 2)` means that the folder is not there: either it was moved or renamed, or the mount in `compose.yaml` no longer points at it. If the folder was moved, put it back and press **Try again**, or wait a minute for Hatchdoor to find it. If the mount is wrong, fix it in `compose.yaml` and run `docker compose up -d`, because a running container cannot see a new mount. While the folder is missing, the Vault shows nothing, not even notes Hatchdoor read before it went away.

If the page says **This Vault's notes haven't been downloaded from Git yet**, there is no folder to fix: Hatchdoor makes that folder itself with the first download. See [[#Git sync is failing]] for what stops it. While Hatchdoor makes its very first attempt, the page says **This Vault's notes are being downloaded from Git for the first time** instead, and there is nothing to do but wait.

If the page says **This Vault's folder is not in the downloaded Git repository**, the repository has no folder by the name set under **Folder** on the Vault's page. If that is a typo, save the right name, and Hatchdoor downloads the repository again. If the folder was renamed in the repository after Hatchdoor had downloaded it, save its new name the same way. If it was deleted there, put it back in the repository: the next sync downloads it and the Vault shows its notes again. Press **Try again** to sync at once. Until then Hatchdoor pushes nothing and never records the missing notes as deleted by you. If someone deleted the folder from the checkout on the server instead, put it back there with Git (`git restore`), then press **Try again**. If you moved the checkout away yourself and the folder is in the repository, press **Try again**. The page keeps saying the folder is missing when a later sync fails for another reason, such as a refused sign-in, and shows that failure beside **Sync**. Fix that one too, or no sync can bring the folder back.

If you can read and search notes but the edit controls are missing, `local_content` reports `read_only`: user `65532` can read the folder but not write to it. That is a read-only Vault and not an error. Give that user write access the same way if you want to edit. The edit controls come back within a minute, and a folder made read-only while Hatchdoor runs turns read-only on screen just as quickly.

## Editing a note fails but creating one works

An agent's failed write reports `write_failed`. This section covers one cause of it, which Hatchdoor 2.7.0 removed, so you should not meet it on this version. For any other failed write, go to [[#A write fails for some other reason]].

The pattern was easy to recognise: creating a note succeeded, and every edit, append, rename, move, archive, delete and attachment change failed with `write_failed` and a message of `Invalid argument (os error 22)`. Reading, search and Git sync all worked, and `local_content` reported `read_write`, correctly, so permissions were never the cause and `chown` could not fix it.

The cause was the filesystem. Hatchdoor commits a save by swapping the new copy of the note with the old one in a single step, and not every filesystem can do that. ZFS gained the ability in OpenZFS 2.2, and Ubuntu 22.04's standard kernel ships 2.1.5. Confirm with `zfs version` on the host and look for `zfs-kmod-2.1.x`. btrfs gained the ability in Linux 4.7, so some NAS systems, such as Synology DSM on Linux 4.4, lack it too. Check the host kernel with `uname -r`. Anything mounted through FUSE cannot do the swap either.

Since 2.7.0 Hatchdoor falls back to checking the note and then replacing it, so every write works on those filesystems. If you see the pattern, the install is older than that: [[How to upgrade Hatchdoor|upgrade it]], and nothing else is needed. Nothing was damaged while it was failing: those writes were refused, not half applied.

A Vault on such a filesystem writes with slightly weaker protection, and Hatchdoor tells you so in two places:

- The server log carries one line per Vault at startup, naming the Vault and what the weaker protection costs.
- `GET /api/v1/vaults/{vault_id}/write-capabilities` reports `atomic_compare_and_swap: false` and adds a matching sentence to its `warnings`, which is also what the Web UI shows above the note. Closing the warning hides it for that Vault in that browser.

On a FAT32 disk, such as a USB stick, with Linux 6.0 or later, only renaming, moving, archiving and deleting are affected. The log line says so, and the route still reports `true`, because it answers for saves.

[[Install Hatchdoor with Docker Compose]] has the full explanation of what that weaker protection means in practice.

> [!note]
> This is not one of the five Vault status axes, and no `*_error` field carries it. A Vault in this state is fine on all five. The answer is on the write-capabilities route and in that startup log line.

## A write fails for some other reason

Any save that fails for a filesystem reason is written to Hatchdoor's own log, not only to the log of the agent or browser that asked. Check the server log first; it names the Vault and the underlying error.

Creating, renaming or moving a note to a name that is too long is not such a failure, and the log does not name it: the dialog, or your agent's error, says whether to shorten the note's name, a folder's name or the path as a whole. Most file systems allow 255 bytes, `.md` included. That is about 250 plain letters, fewer with accents, emoji or a script such as Japanese, and some encrypted NAS folders allow only 143.

One failure deserves its own treatment: `write_recovery_required`. It means the opposite of every other write failure. The new content was written and then could not be checked or put back, because something outside Hatchdoor changed the Vault directory mid-write. Do not retry it. The message names the note and the leftover file holding the previous content, and a person has to decide which version the note should keep. It is logged on the server too.

## Git sync is failing

Read the failure from the Vault's Git console first. It is headed **Sync** on a Vault with a remote and **History** on one without, and its button reads **Sync now** or **Commit now** to match. Each failure has its own fix:

- **Authentication failed** (`managed_git_authentication_failed`): the remote rejected the stored HTTPS token, with a 401 or a 403. Hatchdoor sends the token once per attempt and then stops: it does not retry on its own, so an expired token never turns into a stream of failed logins your Git host might block. Save a new token under **Sign-in** on the Vault's page, then press **Try again**. See [[How to set up a Git-backed Vault]]. A remote that redirects to a different host is reported the same way, because Hatchdoor sends the token only to the host in the Vault's repository URL. Put the address the redirect points at in the URL instead.
- **Branch not found** (`managed_git_branch_not_found`): the remote has no branch with the name set on the Vault, often a typo such as `mian`. Hatchdoor tries once and then waits rather than downloading the repository again on every retry. Correct the branch name, or create the branch on your Git host, then press **Try again**. A name Git itself does not allow, such as `a..b`, is refused when you save the Vault.
- **Clone/fetch failed, or the remote is unreachable**: a network or DNS problem, or the repository URL itself is wrong. Check that the URL resolves from the machine the container runs on, which may differ from your own. A remote that stops answering is reported the same way: Hatchdoor gives up after 15 seconds trying to connect or 120 seconds without data, and retries on its own. An interrupted clone needs no cleanup: the next attempt removes what it left behind and clones again.
- **A file of 2 GiB or more** (`managed_git_file_too_large`, "file too large"): Hatchdoor cannot sync one file that large. The limit keeps a remote from using up the server's memory. Nothing is lost: Hatchdoor starts no change to the files on disk that it could not finish, and commits it could not push stay in the checkout. Hatchdoor tries again only at the next scheduled sync or when you press **Try again**. What to do depends on where the file is:
  - **New or changed in the Vault**, on a Two-way Vault. Hatchdoor leaves the file out and commits and syncs everything else, because once pushed it would keep Hatchdoor from ever cloning the repository again. The Vault's page names the file, once no other sync failure, such as a conflict or a refused sign-in, is showing there. The file stays on disk as it is, and if it was smaller when it was last committed, that version stays in the repository. Make the file smaller, or move it out of the repository's folder altogether. Moving, renaming or deleting a file that was committed before takes its old version off the remote at the next sync, as for any other file. Deleting it in Hatchdoor is not enough, because that moves it to the Vault's `.hatchdoor-trash` folder: delete it there too. A file that was never committed can also stay where it is if you list it in a `.gitignore` inside the Vault's folder. Then press **Try again**. Until you do, Hatchdoor commits your other saves at most once every five minutes. If the remote changes a file at the same path, the whole sync waits, because taking that change would write over yours.
  - **Only on the remote**, so Hatchdoor would have to download it. The Vault's page cannot name the file. It counts even when a later commit deleted it, because a clone downloads the whole history. Take the file out of the repository's history, or point the Vault at a new repository without it, then press **Try again**.
  - **Already committed at that size**, and this sync would have to read it or write it again, usually because it was renamed or deleted on one side. The Vault's page names the file. Git itself has no such limit: in that checkout, run `git pull --no-rebase` and, on a Two-way Vault, `git push`, then press **Try again**. [[#Without the button]] says where the checkout is and what Git needs there. While nobody renames, changes or deletes the file, the Vault keeps syncing around it.
- **The checkout could not be installed**: the clone itself worked, but Hatchdoor could not move it into place. The message says why, with the underlying error. A common cause is a filesystem that cannot swap two files in one step, described in [[Install Hatchdoor with Docker Compose#If your filesystem cannot swap two files in one step]].
- **The push was rejected by the remote** (`managed_git_push_rejected`): Hatchdoor reached the remote and sent its commits, and the remote refused them, because of a protected branch, a server-side hook or a quota. The message carries the remote's own reason. Nothing landed on the remote, and nothing local was lost. Change the remote's rules or point the Vault at a branch it may push to, then press **Try again**.
- **A conflict with the remote** (`managed_git_conflict`): the same notes changed on both sides. Hatchdoor leaves the checkout exactly as it was, with no conflict markers in your notes and no extra copies of them, and lists the conflicting files. When a note was renamed on one side, the list also has its old name. The failure stays on the Vault's status while Hatchdoor keeps committing your saves locally, until a sync succeeds. Hatchdoor never chooses a winner. Publish its side to a branch on the remote and merge it there. See [[#Resolving a sync conflict]].
- **A conflict over a note Git ignores** (also `managed_git_conflict`, on a Two-way or Pull-only Vault): the listed files sit where the checkout's `.gitignore`, `.git/info/exclude` or `core.excludesFile` says Git should not look. Hatchdoor writes notes there but never commits them, so they exist only on the server. The remote now holds a file at the same path, or a file named like the ignored folder, or a folder named like the ignored file, and taking it would destroy your note, so the sync stops before writing anything. Publishing a recovery branch does not help here, because the ignored note is never committed to it. Move or rename the listed notes out of the remote's way, or remove the remote's file, or, on a Two-way Vault, stop ignoring that path so Hatchdoor commits the note and the conflict becomes an ordinary one, then press **Try again**.
- **A conflict over a note you hid from Git** (also `managed_git_conflict`): the listed notes are marked `skip-worktree` in the checkout, by a sparse checkout or by `git update-index --skip-worktree`, are still on disk, and the remote changed them. A hidden note that is not on disk stops nothing: the remote's change goes into the repository, and the file stays off the disk. A note you staged as new before you hid it is listed on any change from the remote. Hatchdoor never commits such a note or writes over it, so the sync stops before writing anything, and publishing a recovery branch does not help. Pause the Vault first, because a note that is unhidden while missing counts as deleted, and one with edits of its own gets them committed. Copy any edits you want to keep out of the repository. Then, in that checkout, run `git sparse-checkout disable` or `git update-index --no-skip-worktree <file>`, put the committed version back with `git checkout -- <file>`, and resume the Vault. A note that was never committed needs no `git checkout`: move it out of the repository instead.
- **Files changed by hand in the checkout** (`managed_git_dirty_working_copy`, shown as **sync stopped** in the sidebar). Files in the Vault's repository changed outside Hatchdoor where it will not commit them for you: outside the Vault's own folder, or any local change at all on a Pull-only Vault. The Vault's page lists them. A folder is listed when the remote changed something inside it and Hatchdoor cannot open it, or when it holds a Git repository of its own: let Hatchdoor open it, or move it away. Your notes keep saving to disk. Only commit and sync wait. Commit, revert or remove those files with Git in that checkout, then press **Try again**.
- **An unfinished merge in the checkout** (`managed_git_operation_in_progress`): the checkout is part-way through a merge (or a rebase, cherry-pick or revert), usually because someone is resolving one by hand, or because Hatchdoor was stopped, or the disk was full, while it wrote a merge. A merge that conflicts is never left open: it writes nothing to the checkout. Hatchdoor refuses to commit or sync it, because doing so would record conflict markers, and leaves it exactly as found. The Vault's page lists the files that still have conflicts. Finish or abort the operation with Git in that checkout (`git merge --abort` undoes one you began). When Hatchdoor was the one interrupted, notes may be cut short: look at `git status` first, put back each changed note with `git restore <file>`, delete the new files the remote brought, and then run `git merge --abort`. The remote still has them all. Then press **Try again**. A Vault using **Local history** reports the same situation as `existing_git_local_history_manual_recovery_required` and needs the same fix.
- **Files with unreadable names** (`managed_git_unsupported_file_names`, or `existing_git_local_history_unsupported_file_names` for **Local history**): a file in the Vault has a name that is not valid UTF-8 text, usually one copied from an old system using another character set. Hatchdoor commits and syncs everything else and leaves only those files out, and the Vault's page lists them with each unreadable byte written as `\xNN`, as in `caf\xe9.md`. They are still on disk. Until they are renamed, the Vault reports this after every commit, so Hatchdoor commits your other saves at most once every five minutes rather than after each one. Rename them, then press **Try again**.
- **Files or folders Hatchdoor cannot open** (`managed_git_unreadable_files`, or `existing_git_local_history_unreadable_files` for **Local history**): the permissions on a file or folder keep Hatchdoor out, or the disk under it stopped answering. Hatchdoor cannot tell whether notes in there changed or were deleted, so it leaves them in the repository as they were last committed and commits and syncs everything else. The Vault's page lists what it could not open. A folder that was closed before any of its notes were committed is not listed, as with a disk's own `lost+found`. While a `.gitignore`, `.git/info/exclude` or `core.excludesFile` is on the list, new files under it wait too, because Hatchdoor cannot tell which of them to keep out, and so do deletions, because one may be half of a rename. Give the user Hatchdoor runs as permission to read it, as described in [[#Permission denied reading or writing the Vault]], then press **Try again**. Until then Hatchdoor commits your other saves at most once every five minutes. On a Pull-only Vault such a file counts as changed by hand (above).
- **A Git repository inside the Vault** (`managed_git_nested_repository`, or `existing_git_local_history_nested_repository` for **Local history**): a folder in the Vault holds a repository of its own, usually a project cloned into it. Git does not look inside such a folder, so Hatchdoor leaves it out, commits and syncs everything else, and lists the folder on the Vault's page. It changes nothing in the folder. Move it out of the Vault, or, if you do not need its own history, delete the `.git` in it so that its files become ordinary files of the Vault. To keep it where it is, list it in a `.gitignore` inside the Vault's folder. The same message appears when notes sit in a folder that the repository tracks as a submodule but that is no longer one: run `git rm --cached <folder>` and then `git commit` in the checkout, and Hatchdoor commits the notes at the next sync. It also appears when the Vault itself lies inside such a repository or submodule, because its notes then belong to that one's history: use that repository for the Vault instead. A submodule you added yourself with Git is no failure, and Hatchdoor commits its new position. Then press **Try again**.
- **The repository is missing** (`existing_git_local_history_repository_missing`, on a **Local history** Vault): the Vault's folder, or the checkout it sits in, no longer has a usable `.git`: it is gone, perhaps after a restore that left it out, or empty, or a `.git` file pointing at a folder that no longer exists. Hatchdoor commits only into the Vault's own repository, so it commits nothing, even when a repository further up holds the folder, and does not retry. Your notes are untouched. Put the `.git` folder back from a backup, or run `git init` in that folder to start a new history, then press **Try again**.
- **Changing the repository refused** (`checkout_set_aside_failed`, "Nothing changed"): a new repository URL, branch or folder on a Vault that Hatchdoor downloaded first commits the old checkout's notes and moves it aside, and that failed. The message gives the reason, most often files changed by hand outside the Vault folder, which a Vault commit never takes. A new or changed file of 2 GiB or more in a Two-way Vault is another, since no commit takes that either: move it out of the repository's folder first. A checkout that is a mount of its own, or whose parent folder is closed to Hatchdoor, can't be moved aside either. When the message says that an earlier move has not ended yet, Hatchdoor stopped during one and could not finish it at its start: the log has a line naming both folders and what is in the way, and the next start tries again. Nothing moved and the Vault keeps its old setup. Clear the reason the message names, then save again.

  When the message says the checkout no longer matches what Hatchdoor cloned, Hatchdoor cannot commit in it at all: someone switched its branch or remote by hand, left it on a single commit rather than a branch, or it dates from an older release whose first clone was cut short. Its sync fails with `managed_git_validation_failed` for the same reason. Move it yourself. Pause the Vault, then move its folder somewhere else on the server. **Where this Vault came from** on the Vault's page tells an admin which folder that is. When it names none, the folder is `vaults/<Vault ID>/repository` in Hatchdoor's state folder (`/data/state` in the container). Keep what you moved: it holds any notes the remote never received, which you can commit and push from it with Git. Then save the change again, and the Vault clones the new repository when you resume it. To keep the same repository instead, for a Vault in the state folder, resume the Vault and press **Try again**: with no checkout in place, it clones afresh, as long as the folder the Vault is kept in is still in the repository. Without the button press it waits for its next scheduled sync.
- **Local commits ahead on a Pull-only Vault**: the checkout has commits the remote doesn't, and a Pull-only Vault never pushes. Hatchdoor did not make them: such a Vault refuses every write, so you committed them yourself, by hand or before you switched the Vault to Pull-only. Hatchdoor reports that local history and the remote have diverged, and it neither pushes your commits nor discards them. Switch the Vault to **Two-way** if you want them pushed. A Pull-only Vault is meant to be read from, not committed to.

### Resolving a sync conflict

When a sync stops on a conflict, Hatchdoor's side exists only in its own checkout on the server. You resolve it on your Git host instead, from a branch Hatchdoor publishes there.

If the listed files are notes in a path Git ignores, a recovery branch cannot help, because those notes are never committed to it. See **A conflict over a note Git ignores** under [[#Git sync is failing]]. Nor can it for notes you hid from Git, see **A conflict over a note you hid from Git** there.

1. On the Vault's page, press **Publish my side to a branch**. Hatchdoor commits any pending saves and pushes them to `hatchdoor-recovery/<branch>/<vault id>` on the Vault's remote. The page shows the branch name with a **Copy** button and, for an HTTPS remote, a link to it.
2. On your Git host, or in any clone, merge that branch into the Vault's own branch and resolve the listed files there, the way you would any other merge.
3. Press **Try again** on the Vault's page, or wait for the next scheduled sync. Once the Vault's branch contains your resolution, the sync goes through and the conflict clears.

Hatchdoor only adds to the recovery branch. It never force-pushes, never touches the Vault's own branch while publishing, and never deletes the branch, so delete it on the host once you are done, or leave it for the next conflict to reuse. Saves you make after publishing are not on the branch until you press **Publish again**. A note on the conflict list shows a notice in the editor, because editing it before the conflict is resolved can cause the same conflict again.

The page says so when a publish did not go through. If someone added commits to the recovery branch, Hatchdoor leaves it alone and does not overwrite them. Merge the branch as it is, or delete it on the host and publish again. If the remote refused the branch, the page gives the remote's reason. The usual one is a token or branch rule that only allows pushing to the Vault's own branch.

An agent with a key at **Manage** can publish it too, with `publish_recovery_branch`, on a Vault you own; see [[MCP tools reference#Vault collection: discovery and management]].

#### Without the button

You can also resolve the conflict directly in the Git checkout Hatchdoor syncs.

- **Existing checkout**: the folder you pointed the Vault at.
- **A repository Hatchdoor downloaded**: the folder the Vault's page names to an admin, in `people` on the server. For one downloaded before version 3.0 or without a people folder, Hatchdoor keeps the clone at `vaults/<vault id>/repository` in the directory that holds `vaults.json`, which is `/data/state/vaults/<vault id>/repository` inside the container by default. The Vault ID is on the Vault's page.

The container image has no shell and no Git, so work on the mounted volume from the host. The files belong to the image's `nonroot` user (UID 65532), so run Git as that user or fix ownership afterwards, or Hatchdoor will fail to write to the checkout.

1. In the checkout, run `git pull` without switching branches. Git stops on the same files the Vault's page lists. Hatchdoor keeps the remote's token in its registry, not in the checkout, so Git asks for credentials of its own.
2. Edit each listed file to the version you want, then `git add` it and `git commit`.
3. Run `git push`, then press **Try again** on the Vault's page.

While you are part-way through, Hatchdoor reports `managed_git_operation_in_progress` and leaves the checkout alone, so it cannot commit your half-resolved files. Avoid editing the conflicting notes in Hatchdoor until you have pushed.

> [!note]
> A Vault reporting `git: pending` is not stuck. That is its normal state while a clone or fetch is under way. Treat it as a problem only if it stays `pending` well past the Vault's sync interval.

## "Is this Vault still syncing on schedule?"

`GET /api/v1/vaults` reports `last_checked_at` and `next_attempt_at` for every Vault with a remote. Answer the question from those and not from the repository's Git history. `last_checked_at` is when Hatchdoor last tried, whether or not the check succeeded, so read it next to the Vault's Git status: a Vault that is checking on schedule but failing every time shows a recent `last_checked_at` and an `unavailable` status with the reason. A check that finds nothing new leaves no trace in `git log` or `git reflog`, so an unchanged remote-tracking branch does not show that Hatchdoor stopped checking. Usually there was nothing to fetch.

If `next_attempt_at` is more than about a minute in the past, something is wrong. If it is in the future, the Vault is waiting out its interval. **Sync now** on the Vault's page overrides it, and shortening the Vault's sync schedule brings `next_attempt_at` forward to one new interval after `last_checked_at`. The exception is a Vault retrying after a failed check: the retry's own timing wins and `next_attempt_at` does not move. Read it next to the Git status: on a `ready` Vault a shortened schedule moves it, on an `unavailable` one it may not until a check succeeds. Restarting Hatchdoor does not force a sync: a Vault inside its interval resumes the countdown across a restart.

## Search returns nothing, or not what you expected

"No close match. These are the nearest notes." above the results means that search by meaning found nothing really near your words. Try other words, or Keyword mode. [[How indexing and search work]] says how Hatchdoor decides.

In the browser, switch **Mode** to **Keyword** when you are looking for an exact word, name or ID; search by meaning can rank a note with the exact word below notes that are closer in meaning. For agents, first check that a search is what you want. `search_notes` finds notes by meaning and ranks them. If you want every note with a tag, in a folder or with a frontmatter property, use `query_notes`, which selects without ranking and never comes back empty for want of a good enough match. It also reads every layer, so it can select a demoted note that an ordinary search would not show you. If you want every note that contains an exact string, with a count, use `find_text`: a keyword search ranks notes that hold any one word of the query, so its list is not a list of occurrences.

If a search is what you want, remember that search looks only at the **default surface** unless you ask for more. If the note you expected lives under a [[The layer system|layer]], it won't appear in an ordinary search. [[How to organize a Vault with layers]] explains how to search across layers on purpose. If a Vault's `search` status is `browsable` rather than `ready` (see above), semantic search over it isn't available yet, but keyword search and browsing already work.

A keyword search that reports a time limit exceeded its 750 ms SQLite budget. Try fewer terms. Repeating a word does not help: Keyword mode ignores duplicates, uses only the first 8,192 bytes and stops at 64 distinct terms. `get_frontmatter` reporting `invalid_frontmatter` can also mean the YAML block exceeds 16,384 bytes; shorten it in the note itself. The note remains readable.

## A saved query shows a message instead of a table

A fenced `base` block is drawn as a table only when Hatchdoor understands all of it. It supports part of Obsidian's Bases syntax, listed in [[Supported Markdown reference]], and refuses the rest, because a filter applied halfway gives a wrong list that looks like a right one.

- **"Not evaluated."** followed by a reason: the block uses something outside that list that could change which notes appear, such as a formula, a second view, `sort` or a function Hatchdoor does not know, or its YAML does not parse. The reason names the part to change, down to the function or the line of YAML.
- **"Stopped."** followed by a reason: the query is fine, but running it would pass one of Hatchdoor's limits. The saved queries in one note scan at most 20,000 notes between them, each one scanning the whole Vault once, and one note may hold at most 10 saved queries.
- **A line saying something is not supported** under a table that has rows: the block asks for grouping, summaries, or a view type other than a table. Hatchdoor draws the plain table instead. Every row is there; only that presentation was left out.
- **A line about a name** under an otherwise normal table: the `<!-- hatchdoor-query: name -->` marker before that block names it with something other than lowercase letters, digits and hyphens, or another block in the same note uses the same name. The rows are unaffected. A shared name addresses neither block until one of them is renamed.
- **A line about a marker that names nothing**, where the marker sits: a `<!-- hatchdoor-query: name -->` comment has no `base` block after it, or has something other than blank lines between it and the block. Nothing else in the note is affected.
- **"No matches."** is an answer and not an error: the query was read and checked against every note, and nothing qualified.
- **"Showing the first N notes"** means rows were held back by the `limit` the block sets. **"Truncated:"** means Hatchdoor's own ceiling of 500 rows held them back and more notes qualify.

If a table looks out of date right after you edit another note, the Vault's index may still be catching up (see the `search` status above). The saved query reads its rows from that index, and it is worked out again every time you open the note.

## Hatchdoor won't show inside another page

Hatchdoor refuses to be shown inside a frame on another page, such as a dashboard tile (Homarr, Heimdall), a Home Assistant iframe panel or a web page of your own. The browser shows an empty box or a message such as "refused to connect" in its place. This is on purpose, and there is no setting to turn it off.

The reason is a trick called clickjacking. A malicious page can load your Hatchdoor in an invisible frame and line up its buttons under something you think you are clicking, so you change or delete notes without seeing it. Your browser is signed in, so the clicks would count as yours. Every answer Hatchdoor sends now carries `X-Frame-Options: DENY` and a `Content-Security-Policy` with `frame-ancestors 'none'`, which tell the browser never to draw it inside another page.

Fix: open Hatchdoor in its own tab or window, or make the dashboard tile a link instead of an embedded frame. On a phone or tablet, installing it as an app from the browser menu gives it its own window.

## The top of the app is blurred on an iPhone

When Hatchdoor is opened from the Home Screen, the orange line and the top of the bar under it look smeared, while the same page in Safari is sharp. This is a fault in iOS 27 before version 27.3: iOS draws a blur behind the clock, and it reached too far down over the app.

Fix: update the iPhone to iOS 27.3 or later, in **Settings > General > Software Update**. You don't need to change anything in Hatchdoor or add it to the Home Screen again.

---

Related: [[Connect your agent]] · [[How to set up a Git-backed Vault]] · [[Install Hatchdoor with Docker Compose]] · [[HTTP API reference]]
