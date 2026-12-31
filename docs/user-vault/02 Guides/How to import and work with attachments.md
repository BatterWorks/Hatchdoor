---
tags: [type/how-to, topic/attachments]
---

# How to import and work with attachments

An attachment is any file in a Vault that is not Markdown and that a note refers to. This page covers adding attachments, from the Web UI and from an agent, and managing them afterwards. For the embed syntax, see [[Supported Markdown reference#Images and PDFs]].

Three lists of file types apply, and people often mix them up:

| | Which types | Why it is drawn there |
| --- | --- | --- |
| What may be **uploaded** | `png`, `jpg`, `jpeg`, `gif`, `webp`, `avif`, `bmp`, `pdf` | Hatchdoor's rule for what may enter a Vault through it. |
| What Hatchdoor will **manage** once present | anything that is not Markdown | A Vault is a plain folder you also edit in Obsidian and sync with Git, so it holds video, audio, data and archives whatever Hatchdoor accepts as an upload. Those files are yours, and Hatchdoor can list, move, rename and delete them. |
| What Hatchdoor will **fetch or display** | `png`, `jpg`, `jpeg`, `gif`, `webp`, `svg`, `avif`, `bmp`, `pdf`, `canvas` | What the Web UI can render and `get_attachment` can hand back. A `canvas`, Obsidian's whiteboard, is the exception: it is listed in the explorer and downloaded, not drawn. |

So a `.mp4` screen recording already in your Vault can be listed, moved, renamed and deleted, and it moves with its note. It cannot be uploaded through Hatchdoor, and `get_attachment` refuses to return it. Open it from the filesystem or in Obsidian.

## What may be uploaded

Every upload, from the browser or an agent, is held to the same file types and the same size limits, checked on the server:

| | Allowed on upload | Default limit |
| --- | --- | --- |
| Extensions | `png`, `jpg`, `jpeg`, `gif`, `webp`, `avif`, `bmp`, `pdf` | |
| HTTP upload (Web UI, upload links, and agents holding their key) | | `HATCHDOOR_MAX_ATTACHMENT_BYTES`, 10 MiB |
| Agent downloads (download links and `get_attachment` base64), and the MCP base64 upload fallback `import_attachment` | | `HATCHDOOR_MCP_MAX_BASE64_BYTES`, 5 MiB decoded; the base64 tools stop at about 5.95 MiB even when it is set higher |

You can change both limits in **Settings → Uploads** without a restart. See [[Settings and environment variables reference]].

## From the Web UI

Paste or drop an image or a PDF into a note you are editing. Hatchdoor:

1. Uploads it into an `Attachments/` folder at the Vault root. If a file with that name already exists, it numbers the new one (`report-1.pdf`, `report-2.pdf`, ...) and never overwrites.
2. Writes an embed in the Vault's link style, on a line of its own: under the line your caret is on or the line you dropped the file on, or on that line if it is empty. **Source** writes it at the cursor instead. When **Source** closes before the embed can be written, by a save too, the file is in the Vault but the note does not show it, and a notice says so. A wikilink Vault gets `![[...]]` with a relative path that leads back to the Vault root, even from a note several folders deep. A Markdown-link Vault gets `![](...)`, with the path written in the Vault's path form. See [[Supported Markdown reference#Which link style Hatchdoor writes]].

A file of an unsupported type, or one over the limit, is refused in the editor with the reason: the wrong type, or the file's size and the limit. No part of it is uploaded.

## From an agent, over MCP or HTTP

An agent has three ways to upload, and should check which one applies first:

```text
Call get_attachment_import_config with the target vault_id first. It reports
whether uploads are currently possible for that Vault, which method(s) are
available, their byte limits, and the allowed extensions. Check this instead
of guessing, since it can differ per Vault (a pull_only Git Vault, for
instance, never accepts writes).
```

| Method | When to use it | How |
| --- | --- | --- |
| `create_upload_link` (MCP tool), then send the file to the link | The default. Use it whenever the client can make an HTTP request, including `curl` from a shell-capable agent. It needs no key and no server address. An agent inside an MCP client usually has neither. | Call `create_upload_link` with `vault_id`, `target_relative_path`, and optionally `overwrite`. It returns `upload_url`; `POST` the file there as `multipart/form-data` in a field named `file`, for example `curl -F file=@scan.pdf '<upload_url>'`. The link is good for one upload to exactly that path and expires after five minutes. |
| `POST /api/v1/vaults/{vault_id}/attachments` | Only for a client that holds its agent key, or a sign-in, and knows the server's address itself | `multipart/form-data` with fields `target_relative_path` and `file`. Accepts a sign-in cookie, or an agent key with read and write as a bearer token while MCP and its writes are on. |
| `import_attachment` (MCP tool) | The fallback, for clients that cannot make an HTTP request outside MCP | `content` (base64), `target_relative_path`. The file travels inside the JSON-RPC message, which becomes unreliable as files approach the base64 size limit. Use an upload link whenever you can. |

All three return the same shape: `vault_id`, `attachment`, `rewritten_notes`, `trashed_path`, `cleanup_warning`. None of them adds the embed to a note, so write the returned `attachment.relative_path` into the note yourself, in the Vault's link style. `list_vaults` reports it on each Vault as `link_style` (`wikilink` for `![[...]]`, `markdown` for `![](...)`) and `link_path_form`. Hatchdoor writes what you send as it is and never converts it.

### Importing a Markdown file as a note

An agent that already has a Markdown file on disk, say a report another tool wrote, should not read it and retype it through `create_note`. That pays for the content twice and depends on the model copying every line. Send it through an upload link instead: give `create_upload_link` a target ending in `.md`, such as `Imports/Report.md`, and `POST` the file to the link it returns with `curl -F file=@report.md '<upload_url>'`. The `.md` target makes it a note upload, which bypasses the extension list above.

The file is written the way `create_note` writes a note. Line endings become LF and a final newline is added if missing, and `quality_warnings` says so, so a byte comparison against the source has to allow for both. A file that is not UTF-8 text, or contains a NUL byte, is refused and nothing is written. The answer is a note-write result with the new note's `slug` and `content_hash`.

To re-import over a note that already exists, pass `overwrite: true` and `expected_content_hash`, the note's current hash from `get_frontmatter`. The upload then replaces the note only if nobody has changed it since you read that hash, and otherwise fails with `write_conflict` and leaves their edit alone. The size limit is the same `HATCHDOOR_MAX_ATTACHMENT_BYTES`. The Web UI's drop zone still refuses Markdown files.

> [!tip]
> An agent does not have to use the `Attachments/` folder the Web UI uses. `target_relative_path` is any path inside the Vault. Following the Web UI makes files easy to find by browsing, and an agent with its own filing scheme, such as a folder per note or a `Sources/` layer, works as well.

## Getting one back out

`get_attachment` is the upload flow in reverse, with a link and a base64 fallback. It takes `vault_id`, the `relative_path` as `list_note_attachments` reports it, and an optional `encoding`:

| `encoding` | Returns | When to use it |
| --- | --- | --- |
| `url` (default) | `content.download_url`, a download link, and `content.expires_at` | The default. The link is a full address that carries its own credential, so fetch it as it is, for example `curl -o manual.pdf '<download_url>'`, with no token. It works for that one file, any number of times, for five minutes. Call `get_attachment` again for a new one. It is held to the same size ceiling and rate quota as the base64 path (see [[The security model]]). |
| `base64` | `content.content`, the bytes inline | The fallback, for a client that cannot make an HTTP request outside MCP. Limited by the same `HATCHDOOR_MCP_MAX_BASE64_BYTES` as `import_attachment`, and never above about 5.95 MiB, what one reply can carry. A file over it is refused with its measured size, never cut short. |

`get_attachment` is a read. It works whenever MCP is on, with write mode on or off.

> [!note]
> A link stops working when it expires, when Hatchdoor restarts, when the agent key behind it is cancelled, ends or loses the Vault, or when MCP is turned off. An upload link also stops when **Let assistants change notes** is turned off. Ask for a new one. Behind a proxy or an HTTPS front end, links follow the address the proxy reports in its forwarded headers. If the proxy sends none, or serves Hatchdoor under a path, set **Public address** (`HATCHDOOR_PUBLIC_URL`) so the links point where agents can reach them.

## Managing attachments already in the Vault

These tools act on bytes the Vault already stores, so the upload list does not apply to them: they accept any file that is not Markdown, whatever its extension, including files with no extension at all. Four things are refused. A note, because moving one this way would skip the backlink rewriting and the hash check the note tools do. Use those tools. A folder's `.hatchdoor-layer` marker, because trashing one would change which notes sit on the default surface (see [[The layer system]]). Anything under `.git`, which is the Vault's version history and not your content. And anything inside a folder the Vault ignores, `.obsidian/` included, so an agent tidying attachments cannot reach your Obsidian settings.

| Tool | Does | Write mode |
| --- | --- | --- |
| `list_note_attachments` | Every attachment one note references, without the note's content. Call it before a move or rename to see what the change touches. It finds every picture, PDF and canvas the app shows or opens from the note, by its name alone or by a path from the top of the Vault or the note's own folder, and any other file by its path. Each file is listed once. | Not required |
| `move_attachment` | Moves the file and rewrites every note that referenced it. | Required |
| `rename_attachment` | Renames the file where it is and rewrites every reference. | Required |
| `delete_attachment` | Trashes the file under `.hatchdoor-trash` and rewrites every reference, the way `delete_note` trashes a note (see [[MCP tools reference#Write content tools]]), so you can get the file back from disk. | Required |

Moving or renaming an attachment also updates every Obsidian canvas card that shows it; see [[Supported Markdown reference#Obsidian syntax Hatchdoor does not handle]] for what Hatchdoor does with a canvas.

A note's link follows the file whichever way the path is written, and keeps that form where it still works:

| You wrote | After `Trips/photo.png` moves to `Archive/` |
| --- | --- |
| A path from the top of the Vault, `![[Trips/photo.png]]` | `![[Archive/photo.png]]` |
| The same with a leading slash, `![](/Trips/photo.png)` | `![](/Archive/photo.png)` |
| A path from the note's own folder, `![](../Trips/photo.png)` | `![](../Archive/photo.png)` |
| The name alone, `![[photo.png]]` | Unchanged, since the name still finds it |

A Markdown link to a PDF or a canvas, such as `[Read](report.pdf)`, and a reference-style line, such as `[photo]: /Trips/photo.png`, also inside a quote, a callout or a list, find their file the same way and are followed the same way. Hatchdoor does not open a Markdown link to any other type of file, such as `[See](photo.png)`. Other apps read one from the note's own folder, so when that file moves elsewhere the link gets the path from there, `[See](../Archive/photo.png)`.

A link that still reaches its file is never touched. A name alone changes when it stops finding the file: the file got a new name, went to the trash, or is of a type Hatchdoor does not display, such as a video, which no name finds outside the note's own folder. It also changes when another file of the same name now sits nearer the note and would show in its place. That can change a note that shows the other file, but never what the note shows. A link to a trashed picture, PDF or canvas is written from the note's own folder, because Hatchdoor does not look for trashed files by name.

A `[[link]]` cannot hold every path: a `#`, for one, starts a heading. When a file's new path has such a character and the name alone does not find it, Hatchdoor writes the link in Markdown, with the character encoded: `![[pic.png]]` becomes `![pic\.png](../C%23/pic.png)`.

Reference rewriting goes by the file extension, so a link to a file with no extension is left as written when that file moves. Rename the file to carry an extension if you want its links to follow it.

A note that is not valid UTF-8 text, such as a Latin-1 export from an older tool, cannot have its references rewritten without damaging the bytes that are not text. If one holds a link that would have to change, the call is refused with `link_rewrite_unsupported` and nothing is written; the message names each such note. Re-save those notes as UTF-8 and try again.

### When the note moves or is deleted

Moving, archiving or deleting a note, in the Web UI or through an agent, takes along the attachments it shows or links to that are kept in its own folder or a subfolder of it, in whichever form the note writes them: any form listed above, `![](<media/my photo.png>)`, a reference-style line, or one with `#page=3` at the end. A Markdown link to a PDF or a canvas counts too. One to any other type of file, which Hatchdoor does not open, counts only when it is a path from the note's own folder. An attachment kept anywhere else, such as a shared `Attachments/` folder, stays where it is, and only the moved note's link to it is rewritten, when it needs to be, so it still opens. Links in other notes to an attachment that went along follow it, in any of those forms.

A note at the top of the Vault has no folder of its own, so there the rule is different: an attachment goes with it only when no other note uses it. If any other note shows or links to that attachment, whether by its path, by name alone as in `![[image.png]]`, or with a Markdown link, the attachment stays where it is and that other note is not touched. A rename leaves the note where it is, so nothing moves.

The three mutating tools need `HATCHDOOR_MCP_WRITE_ENABLED` and the same Vault-level `mutate` capability as any other write; see [[MCP tools reference#Write content tools]] for full parameters. To move, rename, or delete several attachments in one round trip, put them in a `batch` call (see [[MCP tools reference#Batch]]); one item can fail while the others succeed, so read each item's `ok`.

---

Related: [[MCP tools reference]] · [[HTTP API reference]] · [[Supported Markdown reference]] · [[Settings and environment variables reference]] · [[Search and change notes with your agent]]
