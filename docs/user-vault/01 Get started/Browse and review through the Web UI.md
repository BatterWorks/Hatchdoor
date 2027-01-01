---
tags: [type/tutorial, topic/web-ui]
---

# Browse and review through the Web UI

The browser and your agent work on the same notes. In this step you open the note the agent just changed and check the change. The rest of the page is a short tour of the browser app, for when you come back to it later.

## Check the agent's change

1. Open `http://localhost:42824` and sign in if it asks. With no note open, Hatchdoor shows a home page: the notes last changed on disk, the notes you last read, and **New note** and **Search**. The list of changed notes starts at six; **Show more** under it adds 25 at a time, until every note is listed.
2. In the sidebar, open the note the agent changed. It is also at the top of **Changed on disk**, a folding section at the top of the sidebar, unless the section is switched off in **Settings → Layout**. The section shows the fifteen latest, and the link under them, such as **and 147 more**, opens the longer list on the home page.
3. Find the new bullet and check it sits under the heading you asked for.

If it is there and nothing else changed, your agent works the way it should.

## Move between Vaults

Once you have more than one Vault, the **Scope** section at the top of the sidebar is the Vault selector. It starts folded and names the scope you are in. Select it, or press `V`, to open the list, then pick one Vault to narrow the app to it, or **All Vaults** to show every Vault that is turned on. The list has your own Vaults and the ones [[How to share a Vault|shared with you]]. On a phone the selector is the row under the top bar.

Narrowing to one Vault while you are reading a note takes you with it: the note you last had open in that Vault comes back, the same way reopening Hatchdoor returns you to the note you left. Pick a Vault you have not read anything in yet, or one where you deleted the last note you had open, and you land on the home page instead, with that Vault's notes in the sidebar. Choosing **All Vaults** or the Vault of the note you are on, or switching while you are in Settings, Stats or the graph, leaves the page you are on alone.

If the Vault you narrowed to is paused, stops working, is disconnected or is no longer shared with you, the selector goes back to **All Vaults** by itself and a notice in the bottom corner says why.

## Find your place in the sidebar

The sidebar shows the note you have open. Opening one from search, a link, the home page or anywhere else unfolds its Vault and its folders, and scrolls its row into view. One Vault is unfolded at a time, so the one that was open folds. You can fold the Vault or a folder again while you read; it stays folded until you open another note. With the app narrowed to one Vault, a note from another Vault has no row until you go back to **All Vaults**.

From the keyboard, press `Tab` until you reach the folder tree. It takes you to the open note when its row is showing, otherwise to the row you used last, or to the first one. From there:

| Key | What it does |
| --- | --- |
| `↓` / `↑` | Next or previous row |
| `→` | Opens a closed folder, or steps into an open one |
| `←` | Closes an open folder, or steps out to the folder around it |
| `Home` / `End` | First or last row |
| `Enter` | Opens the note, opens or closes the folder, or downloads the canvas |
| `Space` | Opens or closes the folder |
| `Tab` | On a folder, goes to its **+** button for a new note there; otherwise leaves the tree |

Moving around never opens a note: that waits until you press `Enter`.

## Find your place in a note

In Reading and Editing, **On this page** lists the note's headings. Select one to jump to it. As you scroll, a vertical line and bold text mark the section you're reading. The introduction has no mark. On a phone, open **On this page** in the top bar to see the current section.

## Search

Select **Search** in the top bar, or press `/` anywhere outside a text field.

- Normal search finds notes by meaning, so "trip to Japan" can find a note titled "Tokyo itinerary" that never says "trip". If the list opens with "No close match. These are the nearest notes.", nothing in your notes comes near what you typed; see [[How indexing and search work]].
- Switch **Mode** to **Keyword** when the exact words matter, such as a hostname, tag, filename, command or ID.

Search always looks in every Vault that is turned on, whichever one the selector is narrowed to. The list down the left of the search panel says how many matching notes each Vault holds, and starts on the Vault you were browsing. Select another Vault to read its matches, or **All results** to see them together. On a phone the same choice is the **Scope** field under the search box.

> [!note]
> Search in the browser when you want to scan results yourself. Ask the agent when you want it to read what it finds and act on it.

## Edit notes

On a Vault Hatchdoor can write to, you can edit notes in the browser. **New note**, at the bottom of the sidebar, creates a note. So does opening a link to a note that does not exist yet: the same dialog comes up with the name filled in. The note opens in a live editor: click anywhere in the body and type, with Markdown syntax showing only on the line you are on. The switch above the note names the three views and fills in the one on screen: **Editing** is the live editor, **Reading** shows the rendered page instead, and **Source** (or `E`) opens the whole note as Markdown with a Save button; [[How to edit notes with the live editor]] covers it in full. The **…** menu in the top bar holds the other things you can do with the open note: rename, move, copy its text or its link, download it, archive or delete it. Deleting a note moves it to the Vault's hidden `.hatchdoor-trash` folder. Links to it stay in your other notes and show as missing. The notice that reports the delete has an **Undo** button, which puts the note and the attachments that went with it back and opens the note. It has no time limit, but it goes when you close the notice or another notice replaces it. If another file has taken the note's place, Undo changes nothing and tells you which one.

If those controls are missing, the Vault is read-only or the instance is a public demo. A note in a read-only Vault says **Read-only** where the switch would be. If they carry a warning that the Vault's filesystem cannot swap two files in one step, editing still works. [[Install Hatchdoor with Docker Compose#If your filesystem cannot swap two files in one step]] explains what that costs. Closing the warning hides it for that Vault in that browser.

Your notes stay plain Markdown files, so you can still open them in Obsidian or any other Markdown app at the same time. Hatchdoor understands both wikilinks and Markdown links between notes, and writes new links in whichever style your Vault already uses.

A note's text is always read straight from its file. Its links and backlinks show an edit made in Hatchdoor straight away. An edit made elsewhere, such as in Obsidian or by a Git sync, can take a few seconds to show up there, or about a minute when your notes are in a Windows folder used through Docker Desktop.

A note can also hold a saved query: a fenced `base` block that lists matching notes, such as every subscription that has not ended yet. The note page draws it as a table, worked out afresh each time you open the note, and each row links to its note. Click a column heading to sort by it; a reload forgets the sort. The table is never written into the file, so another Markdown app shows the block itself. [[Supported Markdown reference]] lists what a saved query can say.

## Get help

Select the **?** button in the top bar to open Help, this manual, beside whatever you are doing. On a phone, Help is the last button at the bottom of the sidebar drawer instead, and takes the whole screen. Help always shows the manual for the version of Hatchdoor you are running. Its search box finds pages by the words in them, and **Open full width** gives a long page the whole screen. Press `Escape` or select **Close** to go back where you were.

Help works before you sign in, too. The sign-in page links to it, and **Can't sign in?** there says [[How to get back in when you are locked out|how to get back in]].

Where you might get stuck, a **How does this work?** link opens Help at the section that explains what you are looking at: the "No Vaults Yet" screen, the search model choice, a Vault list that will not load, the "Sign-in may be required" message, each section of settings in **Settings**, the folder list in **Add a Vault**, and a Vault's own page in **Settings**. On a Vault's page the link follows what is going on with that Vault, such as a paused Vault, a folder Hatchdoor cannot read, or a failing Git sync.

## Manage your own sign-in

Open **Settings** → **Your sign-in and agent keys**. **Sign out** at the top ends your sign-in on the device in front of you. The three lines under it say how you sign in, on how many devices, and how many keys your agents have. Each opens a page.

**Where you are signed in** lists your devices: what each one is, its address, when it signed in and when it was last used. **Sign out** on a line ends that device's sign-in, and **Sign out everywhere else** ends all of them except the one you are using.

**How you sign in** is where you change your password and your phone:

- **Change**, next to **Password**, asks for the password you have now and a new one.
- **New phone**, next to **Code from your phone**, first asks for a code from the old phone. Then you add Hatchdoor to the authenticator app on the new one and type the six digits it shows. The old phone keeps working until you select **Use the new phone**.

If an admin lets you do without a code, you also find **Stop using it** there, which switches your code off and has you choose a password of at least 15 characters. Once you have no code, **Set one up** takes the place of both buttons and starts using one again. While you have none, changes on this page ask for your password instead.

If an admin connected a sign-in service such as Pocket ID, **Connect** next to its name lets you use your account there as well as your password. [[How to connect a sign-in service#Connect your own account]] walks through it. Once that works, **Remove** next to **Password** lets you [[How to connect a sign-in service#Live without a password|live without one]].

**Agent keys** is where you make a key for each of your agents, change one or cancel it. [[Connect your agent]] walks through it.

A new password and a new phone both sign your other devices out. Untick **Sign out my other devices** in the form to leave them signed in.

Signing out another device, or changing your password or phone, asks for the code from your phone, and then not again for 15 minutes. If the service is all you have, you sign in there once more instead. Signing out stops no agent: cancel its key for that.

**Settings** → **People and groups** shows who else is on this server and who is in which group. **Who can open what**, on the same page, is a table of who can open the Vaults you can open ([[How to share a Vault#See who can open what]]). [[How to add people and choose admins]] is for the admins. So is **Settings** → **Security**, which says whether anything about the protection of this server needs a look: [[The security model#The Security page]].

After your password or your codes changed, or your password was added or removed, on another device, a new device signed in as you, somebody used a reset link for you, an admin removed your code, an account at a sign-in service was connected to your sign-in or removed from it, or an agent key of yours was made, changed or cancelled somewhere else, Hatchdoor opens with **Since you were last here**. Select **That was me** if you know about it. Select **That wasn't me** if you don't, and follow the steps. When an admin or an agent of yours did something to your agent keys, it says who. If that is all there is, it asks no such question, and **See my keys** opens your list. [[The security model#Your own page]] says what counts as a new device.

After this server was a public demo, every admin reads there from when to when, and what visitors could look at: [[The security model#When the demo is switched off]].

After an update from 2.x, whoever finished the setup first reads until when their agents can still use the password they shared: [[How to upgrade Hatchdoor#Give each agent its own key]].

## The setup checklist

A new install opens on the **Set up Hatchdoor** checklist instead of an empty workspace. It walks through adding your notes, connecting your agent and trying a search, and ticks each step off by itself once it has really happened. Select **Close the checklist** when you are done; that browser then opens on the workspace as usual. To bring it back, open Help and select **Setup checklist** at the top of Help's home page. See [[Connect your agent#The quick way: the setup checklist]] for the agent step.

## After an upgrade

The first time you open Hatchdoor in a browser after an upgrade, a **What's new** dialog lists the highlights of every release since that browser last looked, newest first. Anything you must do because of the upgrade is pinned at the top under **Action needed**. A highlight's link opens Help at the page that explains it, and **Full changelog** opens [[What's new]]. The 2.8.1 line about the optional usage report also carries its switch, off unless you had turned the report on: one click there turns it on, and leaving it alone changes nothing (see [[Usage report reference#Where you are asked]]). Select **Got it** or press `Escape` and that browser does not show it again until the next upgrade. Each browser keeps its own record, so a phone and a laptop each show it once. A fresh install never shows it, and neither does a browser that blocks site data, since it could not remember that you had seen it.

If you turned on **Tell me about new releases** in **Settings** → **Updates**, a line at the top of the page says when a newer Hatchdoor is out, with a **What's new** link to its release notes and a **How to upgrade** link to [[How to upgrade Hatchdoor]]. Close it with **×** and that browser leaves it closed until the next release.

Finish with [[Understand where your data lives]].

---

Previous: [[Search and change notes with your agent]]
Next: [[Understand where your data lives]]
