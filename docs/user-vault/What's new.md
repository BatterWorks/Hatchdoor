---
tags: [type/reference]
private: true
---

# What's new

What changed in each Hatchdoor release, in a few plain lines, newest release first. Anything you must do before or after upgrading comes first in its release and starts with **Action needed**. The [full changelog](https://github.com/BatterWorks/Hatchdoor/blob/main/CHANGELOG.md) lists every change.

Agents read this page with `read_docs` and the page name `whats-new`.

## v2.12.0 - 2026-12-27

- In Reading and Editing, **On this page** marks the section you're reading as you scroll.
- When nothing in your notes is close to a semantic search, the search dialog now says so above the results: "No close match.
- The sidebar's folder tree works from the keyboard.
- Deleting a note in the web app can be undone.
- Home and the sidebar lead to every changed note.
- A link to a note that does not exist yet can create it.
- The manual's troubleshooting page explains why the top of the app is blurred on an iPhone with iOS 27 before 27.3, when Hatchdoor is opened from the Home Screen.
- Deleting a note no longer removes links to it from your other notes, in the web app and for agents alike.
- The sidebar shows the note you have open.
- The `podman-latest` and `podman-<version>` image tags have stopped, so a Podman install still on `podman-latest` must change its `image:` line to `battermanz/hatchdoor:latest` to keep getting updates.
- On a touch screen the controls that were too small for a thumb are now at least 44px tall: the Vault and folder rows in the sidebar, the scope bar under the top bar, a note's Properties line, the settings index and buttons, and the graph's tag filter.
- A note's three views are one switch, "Editing / Reading / Source", with the view on screen filled in; the view a note opens in had no name before.
- A note in a Vault that takes no writes says "Read-only" where the view switch would be, and the notice that explains why stays closed for that Vault once you close it, where it came back with every note.
- The notice on a note in a read-only Vault is one plain sentence, "This Vault is read-only here.
- An attachment that goes to the trash with its note keeps its folder there, as the note does: `Trips/photo.png` goes to `.hatchdoor-trash/Trips/photo.png`, where it used to land in `.hatchdoor-trash` itself.
- Editing and Reading draw a note the same way, and switching between them hardly moves the text.
- When you leave a note, Hatchdoor finishes saving your last edit in the background, even in a table cell or while an earlier save is still running.
- External search models, update checks and usage reports now trust the system's certificate authorities.
- Saving text that another tab has just saved is no longer a conflict with itself.
- A note that is still being read no longer replaces your own text.
- Source no longer mixes up text that arrives late or from another tab.
- Editing draws the same Markdown links as Reading.
- A wikilink behind a lone backtick counts as a link.
- A picture or file named on the line after `[label]:` or `[text](` follows when it is renamed, moved or deleted, and travels with its note like any other.
- Opening Source and leaving it without typing no longer comes back as an unsaved edit.
- Hatchdoor finds every Markdown link to a note that Reading draws.
- Opening Source right after typing in a note no longer reports a conflict with your own text.
- Renaming a note to a name with a `#` no longer breaks the links to it.
- Renaming or moving a note or a file no longer breaks the properties of a note that links to it in one.
- A hashtag in a code block inside a quote, a callout or a list, or in an indented code block, is no longer a tag, as in any other code.
- A property value you just typed is no longer lost when you leave the note with the cursor still in its field.
- Typing in a note that was deleted while you had it open says so.
- Notes in a folder Hatchdoor cannot open are no longer committed as deleted.
- A sync conflict over a renamed note no longer leaves extra copies in the Vault.
- A folder with a Git repository of its own inside a Vault no longer stops every commit.
- A Git Vault in a sparse checkout syncs.
- A file of 4 GiB or more that was only copied back or touched no longer stops a Vault's sync.
- What a Git Vault says about its last sync stays true.
- Downloading a note takes along every picture and PDF the app shows in it, and an agent asking which attachments a note uses gets the full list.
- A Vault on a FAT disk, such as a USB stick or an SD card, stays readable after you rename, move, archive or delete a note or an attachment.
- In Editing, typing in a table changes only the cell you type in.
- Going from a note in one Vault to a note in another adds only the note you opened to Recently viewed.
- A Git Vault that is still downloading for the first time says so, where it told you to check its address and sign-in and to press a button that was not there, beside a sync status of "Healthy".
- Error messages in the web app say in plain words what is wrong and what to do.
- Graph and Statistics follow a change of scope at once, where they kept showing the Vaults chosen when the page opened until a reload.
- A save that fails while you write in a note is sent again by itself after 5, 15, 30 and 60 seconds and when the connection returns, and its notice has a Try again button beside Review.
- On a phone, a Git Vault's page in Settings no longer runs wider than the screen, a Vault page opened by its address comes into view, the note menu opens over a notice in the corner and the scope bar keeps the whole name of the scope.
- "Create and open" on a note named like the one on screen opens the new note, where the page kept showing the old one under a notice that its address had changed hands.
- On a computer, a very long note title in one of Home's lists is cut short, where it pushed the list past the edge of the screen.
- A Vault's page in Settings knows when it has unsaved changes.
- In Editing, Enter takes a link suggestion in a bullet or a to-do as it does in a paragraph, where it started a new item and left the link broken over two lines; a quick Enter straight after the last letter takes it too.
- On a phone, a tap beside the theme menu or a note's "More actions" menu only closes it, where the same tap also opened the note or pressed the button under it, and a swipe there no longer scrolls the page behind.
- Updated libgit2, the Git library Hatchdoor uses to clone, pull and merge Vaults, to 1.9.8 for its security fixes.
- A Local history commit no longer clears what you had staged in Git outside the Vault's folder.
- A picture or other file keeps showing in every note that uses it when it moves, however the note writes its path.
- A note that shows one of its files under two spellings, such as `![[two.png]]` and `![](./two.png)`, can be deleted, moved and archived again.
- A note name that is too long is refused in plain words, which give the name and say to choose a shorter one.
- On a phone, the graph's first view fits the screen.
- A Vault's page in Settings offers only what a save uses.
- Staying on a page after the "Unsaved changes" question puts the keyboard back where it was, in Settings and in a note's Source view, where the next Tab started from the top of the page.
- In Reading, a note opened from a search shows the bar that steps through its matches, "Match 1 of 2" with Prev and Next.
- In Editing, the matches of a search are marked inside tables too, with the stronger colour on the one you are on, as in Reading.
- The "Unsaved changes" question no longer gets stuck when two things happen in the same instant.
- On a phone, a tap beside the scope sheet or the "On this page" sheet only closes it, where the same tap could press the editor's find bar or selection toolbar and change the note, such as with "Replace all" or Bold.
- A Two-way Vault no longer pushes a file of 2 GiB or more, which no Hatchdoor could download again: the repository could not be cloned until the file was taken out of its history.
- A Git Vault no longer commits notes you hid from Git as deleted.
- What you staged in Git inside a Vault stays staged when a Two-way sync brings in changes from the remote.
- A file replaced by a folder of the same name no longer stops a Git Vault from committing.
- A Git Vault kept in a subfolder of its repository comes back when that subfolder does.
- Picking a Vault as the scope no longer takes you away from a note of that Vault that is still loading or could not be read, where you landed on the home page or on an older note.
- A note that shows a picture already in the trash, because the note it belonged to was deleted, keeps showing it when you move or archive that note into another folder.
- A picture or other file kept in a note's folder goes with the note however the note writes its path.
- A picture or PDF whose path is written with `%20`, as Hatchdoor writes a space itself, now shows and opens.
- Text you type just before going to another Vault's note stays with the note you typed it in.
- In Editing, adding or removing a row or a column from the right-click menu of a table cell changes only that row or column, where it removed the alignment of every column and the spacing of every row.
- In Editing, a table inside a quote or a list, or with spaces in front of it, is changed like any other.
- Code in a note shows as you wrote it.
- A link definition inside a quote, a callout or a list item, such as `> [plan]: Plan.md`, now opens its note, counts as a link and follows a rename, as one at the start of a line does.
- A picture, PDF or canvas stays linked in every folder when its path holds a character a `[[link]]` cannot carry, such as the `#` in `C#`.
- Undoing a delete finds pictures and files that moved or were renamed since, on their own or with another note, where the note came back with a link to the old place.
- Git commands you run while Hatchdoor works in the same repository no longer put your own work in its commits, and a locked Git index no longer leaves notes staged or stops a sync for good.
- In Editing, a code block in a list, a quote or a callout reads as code, on the dark ground and in the colour it has elsewhere.
- In Reading, a numbered list starts at the number it is written with, so a list from 3 shows 3, 4, 5, and a nested one starts at c or iii.
- In Editing, a note opened from a search goes to its first match, or to the heading the result names when the page marks no match, where it stayed at the top.
- At every screen size, Search, the New note dialog and the other dialogs, Help, the theme and note menus, and the explorer drawer on a phone lie over the editor's find bar, its selection toolbar and the right-click menu of a table.
- In Reading, the divider that `---` draws is the app's own thin line, as in Editing, where it was the browser's grey one.
- The "Unsaved changes" question goes away by itself once nothing is left to save, where it stayed with "0 settings you changed are not saved yet." Leaving while a save already runs, in Settings or in a note's Source view, waits for that save and sends nothing twice: you stay and see why when it is refused, and are asked only about what is still unsaved when it went through.
- In Editing, code written with four spaces reads as code, on the dark ground a fenced block has, in lists, quotes and callouts too.
- When a note turns out to be editable, or stops being so, while you are reading it, you keep your place.
- In Editing, the picture under a line is drawn for what Reading draws as a picture.
- **Select all** in the editor's find bar selects every match, up to 1,000 of them, where it kept one, and typing replaces them all, in tables too.
- In Editing, a table you type by hand holds what you typed.
- In Editing, an accented letter or a text from an input method, such as Chinese or Japanese, replaces a match the find bar found in a table, and every match after **Select all**, on Android too.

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
