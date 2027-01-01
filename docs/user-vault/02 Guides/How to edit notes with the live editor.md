---
tags: [type/how-to, topic/web-ui]
---

# How to edit notes with the live editor

On a Vault Hatchdoor can write to, a note opens straight into its editor. There is no edit mode to switch into: click anywhere in the body and type. The Markdown syntax you do not normally see, such as `##`, `- ` and `**`, appears only on the line your caret is on and disappears when you move off it, so the note reads as a page while you write it. Headings, lists, quotes, tables and the space between them look as they do in the Reading view. A few things differ: a first heading that repeats the note's title shows while you edit and is hidden in Reading, and a line break inside a paragraph shows while you edit where Reading runs the lines together. This is the same model as Obsidian's Live Preview. For the Markdown syntax, see [[Supported Markdown reference]]. For browsing and search, see [[Browse and review through the Web UI]].

## Three views of a note

- **Editing**, the default on a writable Vault. The note is set in a column of about 80 characters a line, the same in Editing and Reading, because longer lines are tiring to read. An admin can widen it for the admins in **Settings** → **Layout** → **Note width**: Wide allows about 100 characters, Full the whole page. The whole body is one editor: select across paragraphs, cut and paste whole sections, and undo as far back as you like with `Ctrl+Z` (`Cmd+Z` on a Mac). Mermaid diagrams, math, saved-query tables, PDF embeds and callouts render here too, the way the Reading view draws them, and turn back into their source when your caret lands on them. A saved query shows the rows for the note as it is on disk, so a block you are changing reads as not yet evaluated until it saves. Comments are an exception: `%%` and HTML comments show while you edit and are hidden in Reading, as [[Supported Markdown reference#Comments]] describes. Note embeds are another: `![[Other note]]` shows as written while you edit and as that note's content in Reading, as [[Supported Markdown reference#Embedded notes]] describes.
- **Reading**, the rendered page. Select **Reading** in the switch above the note, and **Editing** to go back: the switch fills in the view that is on screen, and switching keeps your place in the note. Your browser remembers the choice. A read-only Vault and a public demo show this view only.
- **Source**, the whole note as Markdown with a Save button, in the same column as the other two views. Select **Source** in the switch above the note, or press `E`. Use it for a conflict review, or when you want to see the file exactly as it is on disk. Source does not save by itself: if you select **Cancel** or open another page with unsaved text in it, Hatchdoor asks whether to save and leave, leave without saving, or stay.

## Formatting

On a Mac, press `Cmd` wherever this page says `Ctrl`.

| Key | What it does |
| --- | --- |
| `Ctrl+B` / `Ctrl+I` | Bold / italic |
| `Ctrl+E` | Inline code |
| `Ctrl+Shift+X` | Strikethrough |
| `Ctrl+K` | With text selected, a link around it, with the address selected for typing over. With nothing selected it opens search, as it does everywhere else |
| `Enter` in a list | Continues the list; `Enter` on an empty item ends it |
| `Tab` / `Shift+Tab` in a list | Indent / outdent |
| `Ctrl+F` | Opens the find bar above the note |
| `Escape` | Leaves the editor, which saves what you typed |

Select a word or a phrase and a small toolbar appears over it, or under it at the top of the page, with bold, italic, strikethrough, code, highlight and link. Three more buttons at its end turn the line you are on into a heading, a bullet or a to-do, and back again on a second press. A selection that runs over more than one line shows no toolbar; the keys above still work on it.

The highlight button writes a plain highlight. To colour one, type one of Obsidian's colour emoji, such as 🔴, straight after the opening `==`: the highlight takes that colour and the emoji shows only while your caret is on its line. [[Supported Markdown reference#Inline formatting]] lists the six.

The find bar has a field for what to find, with **Next**, **Previous** and **Select all**, and a field for what to put in its place, with **Replace** and **Replace all**. `Enter` in the find field goes to the next match and `Shift+Enter` to the one before. Three options narrow the search: **Match case**, **Regex** for a regular expression, and **Whole word**. The bar stays at the top of the note while you step through matches, and `Escape` closes it.

**Select all** selects every match, in tables too, and what you type next replaces each one, an accented letter or a text from an input method included. The toolbar's keys, such as `Ctrl+B`, work on all of them, and one undo brings them all back. Click anywhere to go back to a single caret. It takes up to 1,000 matches: with more, nothing is selected, and **Replace all** still changes every one.

Type `/` at the start of a line for a menu of what a line can be: a heading, a bulleted or numbered list, a to-do, a quote, a callout, a code block, a divider or a table, or plain text again. Keep typing to narrow it, and `Enter` picks.

Type `[[` and part of a note's title to link to it. Pick one with the arrow keys and `Enter`, and Hatchdoor writes the link in the Vault's link style: `[[Note Title]]` in a wikilink Vault, `[Note Title](path/to/Note%20Title.md)` in a Markdown-link Vault. A title no wikilink can hold, such as `C# tips`, gets the second form in both, and after `![[` it becomes a plain link rather than an embed. Only notes in the same Vault are offered. A wikilink in the editor is looked up the way the Reading view looks it up, by title, alias or path, so it reads as resolved or missing the same in both, and clicking it opens that note, at the heading when the link names one. That works in a table cell too: click beside the link to edit the cell, and it shows as written until you leave the cell. A Markdown link to a note opens from the arrow at its end, since a click on its text puts the caret there. So does a reference-style link, `[text][label]`, whose label shows only while the caret is in the link. [[Supported Markdown reference#Which link style Hatchdoor writes]] explains how the style is worked out.

A link to a note that does not exist yet is red with a dashed underline, as it is in the Reading view. Open it the same way and the **New note** dialog comes up with the name and folder filled in from the link. **Create and open** makes the note and opens it; **Cancel** leaves your caret and your place where they were. In the Reading view, click the link, or move to it with `Tab` and press `Enter`.

The icon at the end of a link to a website opens web addresses (`http` or `https`) and email addresses (`mailto`) only. Other address types do nothing. A Markdown link to a file or to a heading has no arrow: open it from the Reading view.

A table you type by hand, with its `|` and its line of dashes, shows as you write it until the caret leaves it, and is then drawn as a table. In a drawn table, click a cell to type in it. `Tab` or `Enter` goes to the next cell, and in the last cell adds a row. Right-click a cell for a menu that adds or removes a row or a column. The columns keep the alignment they are written with, and the rows you do not touch stay as they are. A picture in a cell shows under the cell's text, and its Markdown shows while you type in the cell.

Paste or drop an image or another attachment into the editor and Hatchdoor uploads it and writes the embed on a line of its own, beside your caret or where you dropped it. Images show under the line that embeds them, also when the line names the image by reference, as in `![alt][label]`. [[How to import and work with attachments]] covers where files land.

## On a phone

Tap into the text to edit. There is no floating toolbar on a phone, because the phone draws its own Cut, Copy and Paste over a selection in the same place; instead a bar above the keyboard carries outdent, indent, bullet, to-do, heading, bold, italic, strikethrough, code, highlight, link, undo and redo, and **Done** closes the keyboard.

## Properties

You can also edit a note's properties, the frontmatter block with its tags, status and so on, in place above the note body, in the Editing and Reading views. **Source** shows them as fields above the Markdown. A list, such as the tags, edits as values separated by commas and is saved in the style the note already used: a list written as `tags: [a, b]` keeps its brackets, and one written as `- item` lines keeps its lines. Properties you did not change are saved exactly as they were, and opening one without changing it saves nothing. A property saves when you leave its field, press `Enter` or `Escape`, or go to another page, and closing the tab with a value you have not left yet asks first.

## Saving

There is no Save button in the editor. An edit saves when you leave the editor, by clicking elsewhere or pressing `Escape`, and also after about two seconds without typing. `Ctrl+S`, or `⌘S` on a Mac, saves at once. A badge above the note shows the state, and moves into the top bar once the top of the note has scrolled out of view:

- **Unsaved**: you have typed something that is not on disk yet. It shows from the first keystroke until the save starts.
- **Saving…**: a save is under way.
- **Saved HH:MM**: the current text is on disk.
- **Not saving**: saving has stopped. See below.

When you open another note, Hatchdoor finishes saving the note you left in the background. This includes text you just typed in a table cell and changes you made while an earlier save was still running. If the save fails, your browser keeps the draft for your next visit.

If a save fails while the note is open, Hatchdoor sends the edit again by itself: when your browser reports that the connection is back, and five times by the clock over about three minutes. It does not when the note was deleted or has a new address, since sending it again could only fail; see below.

Hatchdoor writes the note exactly as you typed it, with the file's own line endings. Nothing reformats it.

## If the page goes away mid-edit

Your browser keeps a local copy shortly after you type, in **Source** as well, and Hatchdoor writes that copy out whenever the tab is closed or hidden. A crash before the local copy is written can still lose the last few keystrokes. Closing or reloading a tab with unsaved text asks for confirmation, including when saving has stopped.

Reopen the note and the unsaved text is back, above a notice saying so, and the interrupted save finishes on its own. If the note changed on disk while you were away, the text is held rather than written over the newer version: the notice sends you to **Source** instead, where you can compare the two.

Opening **Source** and changing nothing keeps no copy, and neither does text you change back to what the note holds. A successful save removes the page's own local copy once nothing newer is waiting to be saved, and a copy from elsewhere only when it holds the text that was saved. It does not remove a different edit held by another tab or left from an earlier visit. If new typing replaces an edit based on an older version, that older edit moves to Settings, **Unsaved drafts**, where it stays available to restore or discard.

With the same note open in two tabs, the browser keeps what you type in each. Reopening the note brings back what you typed last, and the other tab's text is under **Unsaved drafts**, as one entry however long you type. That entry goes by itself when its own tab types on, saves, or throws the text away. A text you throw away in one tab is still kept for another tab that shows it unsaved. Once one tab has saved a text, a save of the same text from the other tab counts as saved, and neither tab keeps a copy of it.

The copy waits for the person who typed it. When somebody else signs in on the same browser, they do not get your text back into a note or a half-filled new note, and do not find it under **Unsaved drafts**. What they type in the same note does not replace it. You get it back the next time you sign in there, also when your sign-in name changed meanwhile. A copy of a note's text that nobody comes back for goes after a week; one under **Unsaved drafts** stays. This keeps people's text apart inside Hatchdoor. It does not hide it from somebody who looks through the browser's own storage, so use a browser profile of your own on a computer you do not trust.

If somebody else signs in from another tab, a page you left open loads again as theirs. Nothing you typed is saved under their name.

If your browser cannot store that local copy, in private browsing, with a full disk or with site data blocked, a notice says so, because the save is then the only thing keeping your edit.

Hatchdoor also waits before updating itself. A new version installs in the background and normally takes effect on a reload; while you have an unsaved edit or the editor has focus, that reload is held back until the edit is saved or you leave the note.

## When editing stops or isn't available

- **"Edits aren't saving. This note changed somewhere else."**: an agent, Obsidian or a Git sync wrote to this note while you were editing. Your changes are kept. Click **Review** to compare your draft with the version on disk and choose which to keep. **Cancel** chooses neither: your text stays in the note, still not saved. A change that left the note with exactly your text is not reported.
- **"Edits aren't saving. Hatchdoor could not reach the vault."**: a save failed for any other reason, either because the connection dropped or because the server refused it. Your text is kept in the browser. Hatchdoor sends the edit again by itself, five times over about three minutes and whenever your browser reports that the connection is back. **Try again** sends it now. **Review** opens **Source**, where you can save from. After those five tries saving stays stopped for this note until you select one of the two or reload the page. If it keeps failing, the problem is on the server, and the server log records every failed save with its cause. See [[How to troubleshoot common problems]].
- **"Edits aren't saving. This note is no longer in the Vault."**: the note was deleted, or renamed outside this page, while you had it open. Your text is kept in this browser, and the notice says so. When you leave the page it goes to Settings, **Unsaved drafts**, where you can restore it as a new note at its old place. The notice leaves that out when the browser has no copy, as when another tab had saved the same text before the note was deleted, or you discarded the copy in Settings. If the note comes back while the page is open, as with **Undo** after a delete, your text is not lost: Hatchdoor saves it, asks you to compare it with a version that came back different, or keeps it under **Unsaved drafts**. Text in **Source** waits for you to save it, or goes there too. **Source** says the same about a note deleted while you write there, and leaving the page then keeps the text in the same place.
- **"Edits aren't saving. This Vault is no longer shared with you, or it was disconnected."**: the whole Vault went while you had unsaved text in one of its notes. Your text is kept in this browser. When you leave the page it goes to Settings, **Unsaved drafts**, where you can restore it in another Vault you can change. If the Vault comes back while the page is still open, the text saves by itself, and text in **Source** waits for you to save it. With nothing unsaved, the page closes the note and shows **Note Unavailable**.
- **"Edits aren't saving. You can only read this Vault now."**: the owner or an admin changed what you can do in this Vault while you were typing. Your text is kept the same way, and goes to **Unsaved drafts** when you leave the page. If you may change the Vault again while the page is still open, the text saves by itself, and text in **Source** waits for you to save it.
- **"This note has a new address, so Hatchdoor stopped saving here."**: the note is still in its place, but its address changed, for instance because another note with the same name was deleted. Click **Open it** to go there; your edits come back and are saved.
- **"This address now opens a different note, so Hatchdoor stopped saving here."**: a note with the same name was created in a folder that sorts earlier, and took over this note's address. Nothing is written into that other note. Your edits are kept for this note's file: click **Open it** to go to the note at its new address, where they come back and are saved. If Hatchdoor could not reach the server to find where the note went, the button reads **Try again** instead. If this note gets its address back while the page is open, your text stays and is saved. When you create that same-named note yourself with **Create and open**, the page opens the new note, and an unsaved edit to the old one goes to Settings, **Unsaved drafts**.
- **"This address now opens a different file than ..."**: the note was moved, renamed or deleted outside this page, by an agent, Obsidian or a Git sync, and its address now leads to another file. Hatchdoor cannot tell a move from a delete, so it stops saving and waits. **Open what is here now** opens that file, and puts any unsaved edit under Settings, **Unsaved drafts**, where you can restore it, as a new note at its old place if need be. A move or rename you make in Hatchdoor itself never shows this.
- **"This note changed on disk while your edit was waiting to save."**: another writer changed the note while you were editing, including when a background read began before you started typing, saved in **Source** or got an unsaved edit back, and returned afterwards. The page keeps your text and its original version check rather than replacing either with the read result. Open **Source** to put the two versions side by side and decide.
- **"This note is part of a sync conflict with the Vault's remote."**: the Vault's last sync stopped because this note changed both here and on the remote. You can still edit it, but an edit made before the conflict is resolved may cause the same conflict again. [[How to troubleshoot common problems#Resolving a sync conflict]] explains how to resolve it from the Vault's settings.
- **`conflict` or `sync stopped` next to the Vault in the sidebar** does not stop your edits. Notes keep saving to disk; only the Vault's Git commit and sync wait until the problem is dealt with from the Vault's settings. See [[How to troubleshoot common problems#Git sync is failing]].
- If the Vault is read-only, or you are on a public demo, the note shows in Reading view and you can only read it. In a read-only Vault the note says **Read-only** where the switch would be, and a notice in the bottom corner says so once for that Vault.

> [!note]
> The detection behind the two messages above that say the note changed, somewhere else or on disk, depends on the filesystem holding the Vault. Hatchdoor normally saves a note by swapping the new copy with the old one in a single step, which is how it notices that something else got there first. Some filesystems cannot do that swap, including ZFS before 2.2, btrfs on Linux before 4.7, anything mounted through FUSE, and a Windows folder used through Docker Desktop. There a save checks the note and then replaces it as two steps, and a change that lands in between is overwritten rather than caught. Your own edit is never lost either way. A notice in the bottom corner of the page warns you, and the server log names the Vault once at startup. Closing the warning hides it for that Vault in that browser. [[Install Hatchdoor with Docker Compose#If your filesystem cannot swap two files in one step]] explains which filesystems are affected.

## Source mode

**Source** above the note, or the `E` key, opens the whole note in a Markdown editor with a Save button. It is always available, and it can change anything in the note. Opening it re-reads the Vault's link style, so a change made in Obsidian applies to the next link without restarting anything. It opens on the text you just typed, even while that text is still being saved, and **Save** then waits for that earlier save to finish. The `[[` completion and attachment paste and drop work here as in the live editor.

---

Related: [[Browse and review through the Web UI]] · [[Supported Markdown reference]] · [[How to import and work with attachments]]
