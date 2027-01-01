---
tags: [type/how-to, topic/deployment, topic/people]
---

# How to set up a public demo

A public demo is a Hatchdoor that anyone can look around in without signing in, and where nobody can change anything. You fill a server with invented people and notes, pick whose view visitors get, and turn a switch on in its setup file. [[The security model#A public demo]] says what visitors can see, what stays hidden and how else a demo differs.

Use a server made for it. Never turn your own household's server into a demo: whatever the person you pick can read, anyone with the address can read too.

## Before you start

- **Install a second Hatchdoor**, with folders of its own: [[Install Hatchdoor with Docker Compose]].
- **Invent everything.** Visitors see the notes, sign-in names, the names of groups, Vaults and agent keys, and the devices of the person you pick, all as they are. Only folders of the server and network addresses are left out.
- **Put HTTPS in front of it**, as for any other server: [[How to put Hatchdoor on the internet]]. A demo works over plain HTTP too, because no password travels. But then a network in between can read along and change what a visitor gets to see.
- **Set the public address** (`HATCHDOOR_PUBLIC_URL`) if links to the demo should show a picture in a chat app.

## Fill it

Fill the server while it is still an ordinary one. Do it yourself as below, or [[#Let an agent fill it|let an agent do it]].

1. Sign in as the first admin and [[How to add people and choose admins|add people and groups]]. Somebody who never opens their invite link stays on the list as invited. To show them as somebody who joined, open their link in a private window and finish it.
2. [[How to manage multiple Vaults|Add Vaults]] and put notes in them. A Vault that syncs both ways with Git keeps the demo from starting, so use **Pull-only** for one from Git.
3. [[How to share a Vault|Share the Vaults]], and [[Connect your agent|make agent keys]] if you want to show those.

## Pick whose view visitors get

1. Open **Settings** → **Security** → **Not a public demo**.
2. Under **Visitors look around**, press **Pick someone** and choose a person. An admin shows the most, with every page of Settings. Before you save, the form lists what visitors will see and what stays hidden.
3. Press **Save**. Hatchdoor asks for the code from your phone.

You can name the person in the setup file instead, with `HATCHDOOR_DEMO_PERSON` and their sign-in name. That one wins over the page.

With nobody picked, visitors get the notes of every Vault that is on, and no Settings.

## Turn it on

1. Look at the same page. When something would keep the demo from starting, the page lists it, with a link to where you put it right.
2. Add this line to the setup file, `.env`:

   ```text
   HATCHDOOR_DEMO_MODE=true
   ```

3. Run `docker compose up -d`. A plain `docker compose restart` does not read the file again.
4. Open the address in a private window. You are in without signing in, as the person you picked.

If it does not answer, `docker logs hatchdoor` ends with the reason. [[The security model#When a demo does not start]] lists them all.

Visitors can open every form and fill it in. The last step answers "This is a demo. Nothing can be changed here."

## Change something later

1. Set `HATCHDOOR_DEMO_MODE=false` and run `docker compose up -d`. Everybody's sign-in, password and agent keys work again as before.
2. Make your changes.
3. Set it back to `true` and run `docker compose up -d` again.

Each time the switch goes off, Hatchdoor tells every admin once, at their next visit, from when to when the server was a demo and as whom visitors looked around. A line about it stays on top of **Settings** → **Security** until that admin opens **Public demo**.

> [!warning] You did not turn a demo on?
> Then somebody else did, and they can reach the setup file on your server. Turn the switch off first. Then look at who can sign in to that computer, and go by what the notice says was open: everything in it can have been read and copied.

## Let an agent fill it

An agent with an admin key can do all of the above without a browser. This part is addressed to the agent. You need a shell on the computer that runs the new server, with `curl` and `openssl`.

### 1. Install the server and make an admin key

Follow [[How to deploy Hatchdoor with an agent]] up to and including its step 5, with these differences:

- Its rule against demo mode does not count here. Its other rules do.
- The sign-in name is an invented one. Visitors get to see it.
- Under "Let agents connect, and make your own key", set `KEY_LEVEL=admin`, and choose a `KEY_NAME` that visitors may read, such as `Claude Code on the laptop`. An admin key needs an end date, a year away at most: in that block, put one in place of the `null` after `"ends_at"`, written like `"2027-06-30T00:00:00Z"`.
- Leave "Create the Vault" out. You make the Vaults below.

Then connect yourself with that key, as in its step 6. There is no Vault yet, so an answer from `list_vaults` is proof enough. An admin key does what its person could do in Settings, except for [[MCP tools reference#Permission model|a few things that take a person]]. Save the key where your client keeps it: it works again each time the demo is switched off.

### 2. Add groups and people

Call `add_group` for each group, then `add_person` with a `sign_in_name` and the `group_ids`. Each `add_person` answers with the `person_id` and, as `link` under `invite`, an invite link.

Somebody has to use that link before they can own a Vault or have an agent key. Finish it for each of them. This makes a password and a key for their codes and keeps neither, because nobody ever signs in as an invented person. It needs `HD` from the deploy page's step 5, and `six_digits` from its setup block, in the same command:

```bash
# finish_invite <invite link>
finish_invite() (
  umask 077
  KEY_FILE=$(mktemp) && trap 'rm -f "$KEY_FILE"' EXIT
  openssl rand -base64 200 | LC_ALL=C tr -dc 'A-Z2-7' | cut -c 1-32 > "$KEY_FILE"
  curl -sS --fail-with-body -X POST "$HD/api/v1/invite" \
    -H "Content-Type: application/json" \
    -d '{"code": "'"${1##*\#}"'", "password": "'"$(openssl rand -hex 12)"'",
         "authenticator_key": "'"$(cat "$KEY_FILE")"'", "authenticator_code": "'"$(six_digits)"'"}'
)
```

Each one answers `{"state":"signed_in", ...}`. Leave it out for somebody you want to show as invited.

### 3. Add Vaults and notes

1. `create_vault` with `"source": {"type": "new_folder"}` makes an empty Vault, which belongs to the person of your key. Like every change to the list of Vaults, it takes the `registry_revision` that `list_vaults` or the last such change answered with.
2. Fill it with `create_note`. Do that before you give the Vault away, because then you may not reach it any more.
3. `share_vault` lets a person or a group in, and `give_vault` makes somebody else the owner.
4. `make_agent_key` gives a person an agent key, except an admin other than the one you work for. You do not need the secret it answers with.

### 4. Turn the demo on

First do step 7 of [[How to deploy Hatchdoor with an agent]], the hand-over. Its command ends your own sign-in, which a demo no longer lets you do, and deletes the files with the password and the key of the first admin. Keep both for your last message, and give them to the person you work for there. They need them each time the demo is off, to change something or to read what Hatchdoor says about the time it was public. In that message, leave out the lines about a Vault of theirs, say that your key is an admin key and until when it works, and add that nobody can sign in while the demo is on.

No agent key can pick the person whose view visitors get, or turn the switch on. Both are lines in the setup file, so add them in the folder that holds `compose.yaml`. The name is the sign-in name of whoever you show:

```bash
cat >> .env <<'EOF'
HATCHDOOR_DEMO_PERSON=alex
HATCHDOOR_DEMO_MODE=true
EOF
docker compose up -d
```

Wait until it is ready, and ask who you are without a sign-in:

```bash
until curl -sf "$HD/ready" >/dev/null; do sleep 5; done
curl -s "$HD/api/v1/session"
```

An answer with that name and `"state":"visiting"` means the demo is on. If it never gets ready, `docker logs hatchdoor` ends with the reason.

From here on your key gets `403`. To change something, set `HATCHDOOR_DEMO_MODE=false` in `.env`, run `docker compose up -d`, and the key works again.
