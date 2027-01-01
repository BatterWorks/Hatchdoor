---
tags: [type/tutorial, topic/mcp]
---

# Connect your agent

In this step you let an AI agent, such as Claude Code or Codex, search and read your notes. Agents connect to Hatchdoor over MCP, the standard way agents talk to tools. Agents cannot connect until an admin lets them. Each agent then gets in with an **agent key** that you make for it. The key works for you alone: the agent reaches the Vaults you can reach, or fewer when you pick some, and never more than you. A new key starts at **Read**, so your agent can search and read, and cannot change anything.

## The quick way: the setup checklist

A new install opens on the **Set up Hatchdoor** checklist. Its third step, **Connect your agent**, does the whole setup below at once:

1. Give the key a name that says which agent it is for, such as `Claude Code on the laptop`, type the code from your phone and select **Connect an agent**. Hatchdoor lets agents connect and makes a key that reads every Vault you can reach.
2. Pick your agent: **Claude Code**, **Codex**, **OpenClaw**, **Hermes**, or **Another app** for any other MCP client. The checklist shows the exact command or settings to paste, with your Hatchdoor address and the new key already filled in.
3. Copy it now. The key is shown only this once. If you lose it, make a new one and cancel the lost one.
4. Paste it into your agent and ask it to use Hatchdoor. The step ticks itself as soon as the agent makes its first request, and names it, for example "Claude Code connected 2 minutes ago".

If you closed the checklist, reopen it from **Help** → **Setup checklist**.

The rest of this page does the same thing by hand, from Settings.

## Set it up in Settings

An admin first lets agents connect, once for the whole server: open **Settings** → **Agent access (MCP)**, turn on **Let assistants connect (MCP)** and type the code from your phone. It counts straight away; you don't need to restart Hatchdoor.

Then make a key, which everyone does for their own agents:

1. Open **Settings** → **Your sign-in and agent keys** → **Agent keys** and select **Make a key**.
2. Name it after the agent and the device it is on, such as `Claude Code on the laptop`.
3. Leave **What it may do** on **Read** for now.
4. Under **Which Vaults**, keep every Vault you can reach, or pick the ones this agent needs.
5. Set an end date if the agent needs access for a while only.
6. Type the code from your phone and select **Make the key**.

Hatchdoor shows the key this one time, with what to paste for Claude Code, Codex, OpenClaw, Hermes or another app.

> [!success]
> Your agent can now read, but it cannot create, edit, move, delete, or attach anything. That is the right first connection.

To configure a Streamable HTTP MCP client by hand, use your Hatchdoor address:

```text
http://localhost:42824/mcp
```

For an agent client on another device, first follow [[Install Hatchdoor with Docker Compose#Optional: expose Hatchdoor to your LAN]]. Then replace `localhost` with the Hatchdoor server's address. Send this header with the agent key, not your own password:

```text
Authorization: Bearer <your-agent-key>
```

> [!warning]
> Hatchdoor refuses an agent that comes from outside your home network over plain HTTP, because its key could be read on the way. For an agent that runs somewhere else, such as one in the cloud, give Hatchdoor an `https://` address first: [[How to put Hatchdoor on the internet]]. Its key then travels encrypted, opens only the Vaults you chose, and stops the moment you cancel it. Somebody who tries keys at random [[The security model#Wrong guesses|has to wait]] after ten wrong ones.

Agents download and upload files through short-lived links that carry the server's address. If an agent reaches Hatchdoor through such a layer, such as a proxy that adds HTTPS, the links use the address the proxy reports in its `Forwarded` header, or its `X-Forwarded-Proto` and `X-Forwarded-Host` headers. If the proxy sends none of them, or serves Hatchdoor under a path, fill in **Public address** in **Agent access (MCP)** with the address the agent uses, for example `https://notes.example.com`. When set, it always wins.

Do not put the key in a note, a prompt, or a screenshot. Anyone with it can do what the key allows, so treat it like a password. If it got out, cancel it: whoever uses it is shut out at the next call.

## Configure your MCP client

The examples below assume the agent runs on the same machine as Docker. If it runs on another device, use `http://<hatchdoor-server-address>:42824/mcp` after enabling the LAN port mapping described above.

### Claude Code

Create `.mcp.json` in your project, or add `hatchdoor` to its existing `mcpServers` object:

```json
{
  "mcpServers": {
    "hatchdoor": {
      "type": "http",
      "url": "http://127.0.0.1:42824/mcp",
      "headers": {
        "Authorization": "Bearer ${HATCHDOOR_AGENT_KEY}"
      }
    }
  }
}
```

Set `HATCHDOOR_AGENT_KEY` in the environment that launches Claude Code, then use `/mcp` in Claude Code to check the connection.

### Codex

Add this to `~/.codex/config.toml`, or to `.codex/config.toml` in a trusted project:

```toml
[mcp_servers.hatchdoor]
url = "http://127.0.0.1:42824/mcp"
bearer_token_env_var = "HATCHDOOR_AGENT_KEY"
```

Set `HATCHDOOR_AGENT_KEY` in the environment that launches Codex. Run `codex mcp list` to confirm that the server is configured.

### OpenClaw

Add `hatchdoor` under `mcp.servers` in `~/.openclaw/openclaw.json`:

```json
{
  "mcp": {
    "servers": {
      "hatchdoor": {
        "url": "http://127.0.0.1:42824/mcp",
        "transport": "streamable-http",
        "headers": {
          "Authorization": "Bearer <your-agent-key>"
        }
      }
    }
  }
}
```

Replace the placeholder with the agent key, keep this file private, and never commit it. Run `openclaw mcp doctor hatchdoor --probe` to test the connection.

### Hermes

Add this under `mcp_servers` in `~/.hermes/config.yaml`:

```yaml
mcp_servers:
  hatchdoor:
    url: "http://127.0.0.1:42824/mcp"
    headers:
      Authorization: "Bearer ${HATCHDOOR_AGENT_KEY}"
```

Set `HATCHDOOR_AGENT_KEY` in your shell environment or in `~/.hermes/.env`. Hermes resolves the variable when it connects to Hatchdoor.

> [!tip]
> Make a key for each agent and each device. You then see which one was used when, and can stop one without touching the others. Two agents on one device cannot share the variable name then, so give each its own, such as `HATCHDOOR_AGENT_KEY_CODEX`.

Try this prompt with your agent:

```text
Use Hatchdoor MCP in read-only mode. Start with list_vaults. Then search the Vault collection for notes about [a topic I care about], read the best match, and give me a short summary. Do not change any notes.
```

The agent should begin with `list_vaults`, use `search_notes`, and call `get_note` only after it has found the note. If it struggles, point it at [[How to work in a Vault as an agent]], which is written for agents.

To check that the connection worked, open **Settings** → **Agent access (MCP)** in Hatchdoor. Once the agent has used a tool, the section names it and says how long ago, for example "Claude Code connected 2 minutes ago". If it still says "No agent has connected yet", the agent never got through: check the address, and that the client sends the agent key and not your own password. **Agent keys** on your own page also says when each key was last used.

Continue to [[Search and change notes with your agent]] when that read-only test works. If the agent cannot connect, [[How to troubleshoot common problems#An agent can't connect over MCP]] matches the error it reports to its cause.

## What a key may do

You choose the level when you make a key, and can change it later.

| Level | What the agent does |
| --- | --- |
| **Read** | Searches and reads notes. |
| **Read and write** | Also changes notes and attachments, where you can. |
| **Manage** | Also shares, renames and removes the Vaults you own, changes their Git settings, and adds new ones. |
| **Admin** | Also adds and removes people, keeps the groups, and looks after everyone's Vaults. |

Give an agent the lowest level that does the job. An agent reads what is in your notes, and a note can hold instructions somebody else wrote. The higher its key, the more a trick like that can do.

Only an admin can choose **Admin**, for an agent of their own. Such a key always reaches every Vault that admin can open and needs an end date, a year away at most. Hatchdoor suggests 90 days. It stops at once when its person is no longer an admin. It can make, change and cancel your other keys, so one agent can set up the rest. Some things stay out of its reach: other admins and their keys, any admin key, deleting the files of a Vault, and the settings that protect the server. [[The security model#Agent keys]] has the whole list.

## Change or cancel a key

**Agent keys** on your own page lists your keys: what each may do, on which Vaults, when it was last used and until when it works. On a phone or in a narrow window the list has only the level, the last use and a word when something needs a look, and the rest shows once you select the key. Select a key to change its name, its level, its Vaults or its end date. The agent keeps the same key, so there is nothing to paste again. Letting a key do more, or reach more Vaults, asks for the code from your phone.

What a key may do stops where you stop. A key at **Read and write** only reads a Vault that you can only read. When you lose a Vault, your keys lose it at the next call.

**Cancel this key** stops its agent at once. A cancelled key cannot come back, and cancelling asks for no code. A key past its end date stops too, and stays in the list until you select **Clear**.

An admin sees everyone's keys under **Agent access (MCP)** and on each person's page, and can cancel any of them or make one for somebody else. Nobody sees a key again after it was made, an admin neither.

## Optional: add a Hatchdoor skill

When an agent connects, Hatchdoor tells it to read [[How to work in a Vault as an agent]] before its first change to a note. If yours skips it, or you want the reminder to load whenever a task mentions your notes, give it a skill: a small instruction file that agents such as Claude Code, Codex and Hermes load on their own when a task matches its description.

```markdown
---
name: hatchdoor
description: Work in my notes through Hatchdoor. Use whenever a task searches, reads or changes notes with the Hatchdoor MCP tools.
---

Before your first write to a Vault in a session, read Hatchdoor's agent guide on the instance you are connected to: call read_docs with page guides/how-to-work-in-a-vault-as-an-agent, then follow it.

That manual matches the Hatchdoor version you are talking to. When it and what you remember about Hatchdoor disagree, the manual wins. For any other question about how Hatchdoor works, try search_docs and read_docs before your memory.
```

Save it as `SKILL.md` in a folder named `hatchdoor` inside your agent's skills folder. The skill holds no habits of its own, only the pointer, so it stays right when you upgrade Hatchdoor.

---

Previous: [[Connect your first Vault]]
Next: [[Search and change notes with your agent]]
