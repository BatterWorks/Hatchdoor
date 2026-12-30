---
tags: [type/reference]
private: true
---

# What's new

What changed in each Hatchdoor release, in a few plain lines, newest release first. Anything you must do before or after upgrading comes first in its release and starts with **Action needed**. The [full changelog](https://github.com/BatterWorks/Hatchdoor/blob/main/CHANGELOG.md) lists every change.

Agents read this page with `read_docs` and the page name `whats-new`.

## v2.12.1 - 2026-12-30

- **Action needed:** If you reach Hatchdoor from the internet, make sure that goes over HTTPS before you update to 3.0, the next major release. [[How to upgrade Hatchdoor#Before you update to 3.0]]
- **Action needed:** Be ready to choose a sign-in name and a password and to set up an authenticator code the first time you open Hatchdoor 3.0. [[How to upgrade Hatchdoor#Before you update to 3.0]]
- **Action needed:** After the update to 3.0, give each of your agents its own agent key within 30 days, because the shared MCP password then stops working. [[How to upgrade Hatchdoor#Before you update to 3.0]]
- To stay on 2.x when 3.0 comes out, name version `2.12.1` in your `image:` line instead of `latest`. [[How to upgrade Hatchdoor#Stay on 2.x]]
- If your agent connects through `mcp-remote` and some calls fail with "Session not found", update `mcp-remote` to 0.20.1 or later. [[How to troubleshoot common problems#An agent can't connect over MCP]]

## v2.12.0 - 2026-12-27

- **Action needed:** If you use `battermanz/hatchdoor:podman-latest`, switch to `battermanz/hatchdoor:latest` to keep getting updates.
- **Action needed:** If Git sync says "file too large", follow the steps for files of 2 GiB or more. [[How to troubleshoot common problems#Git sync is failing]]
- If you delete a note by mistake, choose **Undo** in the notice to bring it back with its attachments.
- Links to a deleted note stay in your other notes and work again when you restore it.
- Open a link to a missing note to create it with the name already filled in.
- The sidebar shows where the note is, and **On this page** follows you as you scroll.

## v2.11.0 - 2026-12-19

- You can use a search model on another server. This is off by default. If you turn it on, Hatchdoor sends your notes and searches to that server.
- When nothing has changed, Hatchdoor no longer rewrites the search cache.
- If you dismiss the filesystem warning, it stays dismissed for that Vault in this browser.

## v2.10.3 - 2026-12-02

- Nothing changes for an install that does not run in demo mode, so this upgrade is optional.
- A public demo can now count its visits with Umami, set with two environment variables. [[Settings and environment variables reference#Web access (environment-only)]]
- A regular install ignores those two settings and never loads an outside script.

## v2.10.2 - 2026-12-01

- Behind a sign-in proxy such as Cloudflare Access, Hatchdoor now takes you to the proxy's sign-in page when its session has ended, instead of asking for Hatchdoor's web token. [[How to troubleshoot common problems#Sign-in may be required]]
- Signing in again also works with a proxy whose login pages are on Hatchdoor's own address, such as oauth2-proxy, Authentik or Pomerium.
- Editing a note's properties in the web app no longer turns a list such as `tags: [a, b]` into the single tag `a, b`. [[How to edit notes with the live editor#Properties]]
- A note that bug already changed still reads `tags: a, b`, and counts as one tag until you put the brackets back by hand.
- You can try changes before a release with the nightly image. [[Install Hatchdoor with Docker Compose#Optional: try the nightly build]]

## v2.10.1 - 2026-11-25

- Going back to a note while it is still saving no longer stops it saving with "Edits aren't saving. This note changed somewhere else."
- Signing in through Cloudflare Access no longer ends on Hatchdoor's "Page Not Found" page in a browser that has opened Hatchdoor before.
- Changing a managed Vault's repository, branch or folder now clones the new repository as soon as the Vault resumes, instead of up to a day later.

## v2.10.0 - 2026-11-14

- **Action needed:** Hatchdoor can no longer be shown inside another page, so a dashboard tile or Home Assistant iframe panel that embeds it must link to it instead.
- **Action needed:** A script that passes the web token as `?access_token=` must send an `Authorization: Bearer` header instead, except for attachments, note downloads and the live update stream.
- **Action needed:** Podman installs now use the same image as Docker, so switch an `image:` line on a `podman-` tag to the plain tag before those tags stop, three releases from now. [[Install Hatchdoor with Docker Compose]]
- A note can now show another note's content inside it, the way Obsidian embeds do, and a link to a block opens the note at that paragraph.
- Highlights can now be coloured the Obsidian way, such as `==🔴text==` for red.
- Settings has a new Layout section that sets how wide notes run and can hide the Changed on disk and Recently viewed lists.

## v2.9.0 - 2026-10-27

- A Git-backed Vault's history now says where each change came from, whether the web app, a named agent or an edit made outside Hatchdoor. [[How to set up a Git-backed Vault#Where each change came from]]
- Hatchdoor no longer takes more and more memory each time it updates the search index, and your existing index carries over when you upgrade.
- Search matches are now readable in the dark theme and marked on the note page even when the match is a whole heading, bold word, link or table cell.
- In a saved query, `today()` and `now()` follow your server's `TZ` setting, and a folder condition no longer picks up a note named after the folder.
- Text you highlight with `==` in the editor now shows as a highlight on the rendered page.

## v2.8.2 - 2026-10-14

- The note page and Help no longer show a note's comments, the text between `%%` marks or inside `<!-- -->`, so visitors to a read-only or demo Vault never see them. [[Supported Markdown reference#Comments]]
- A note embedded in another note now shows as a link to it instead of a broken image.
- What's new now shows every release you missed while away from Hatchdoor, not only the newest one.
- Settings now shows an on/off setting as On whenever it is on, including one set in `.env` as `1`, `yes` or `on`.
- Attachment download and upload links now work for a path that starts with `./`, stop working as soon as you change the MCP token, and never appear in the logs.
- An agent installing Hatchdoor from the deploy page now reads the whole page, so it no longer misses the last step that shows you the web token.

## v2.8.1 - 2026-10-11

- **Optional usage report.** Hatchdoor can send its maintainer one small report a day of how your install is set up, and nothing about your notes, to decide which platforms to test and which parts of Hatchdoor people rely on. It is telemetry and stays off unless you turn it on. Settings shows the exact report under Usage report, and every field is listed in [[Usage report reference]]
- The Docker and Podman images now describe themselves as a release in the usage report. The 2.8.0 images reported a development build from source.
- An agent that installs Hatchdoor from the deploy page now always shows you the web token in its last message.

## v2.8.0 - 2026-10-10

- **Action needed:** An install on 2.4.x or earlier must upgrade to a 2.5.0 to 2.7.x release first, and only then to 2.8.0. [[How to upgrade Hatchdoor#Coming from 2.4.x or earlier]]
- **Action needed:** After upgrading, start a new session in every agent that was connected to Hatchdoor, or reconnect it, because until then its searches fail with "Structured content does not match the tool's output schema". [[MCP tools reference#Compact and full search hits]]
- A new install opens on a setup checklist that takes you from nothing to an agent searching your notes, and you can reopen it any time from Help. [[Browse and review through the Web UI#The setup checklist]]
- Hatchdoor can tell you when a newer release is out, if you turn that on in Settings under Updates. [[How to upgrade Hatchdoor#Hear about new releases]]
- **Optional usage report.** Hatchdoor can now send its maintainer one small report a day of how your install is set up, used to decide which platforms to test and which parts of Hatchdoor people rely on. It is telemetry and stays off unless you turn it on in Settings under Usage report. Every field it sends is listed in [[Usage report reference]]
- A note now opens straight into a live editor, so you click anywhere and type, with diagrams, math and callouts drawn as you write. [[How to edit notes with the live editor]]
