# Hatchdoor

Hatchdoor provides browser and agent access to one or more local Markdown
vaults.

## Language

**Vault**:
A local directory containing the Markdown notes and related assets that
Hatchdoor serves. A vault is local regardless of whether Git backs it.
_Avoid_: Remote vault, Git repository

**Vault ID**:
An immutable identifier unique within one Hatchdoor instance, used by agent
operations, URLs, and configuration to refer to a vault.
_Avoid_: Vault name

**Vault name**:
A human-readable, changeable label shown for a vault in the UI.
_Avoid_: Vault ID

**Git-backed vault**:
A vault whose local contents are versioned and backed up through Git, with an
optional remote repository used for synchronization.
_Avoid_: Git vault, remote vault

**Vault scope**:
The vault or vaults against which a browser or agent operation is performed. A
scope may identify one vault or all available vaults. Agent operations declare
their scope explicitly; mutations always identify exactly one vault.
_Avoid_: Active vault

**Vault tree**:
One vault's folders and notes as a nested structure, grouped per vault and never merged across vaults. Each folder reports the notes held directly inside it, excluding its subfolders. The tree states its vault once; the notes inside it are not separately vault-qualified, unlike the flat results of a search or a recently-modified read.
_Avoid_: Folder tree, file tree, explorer tree (when meant as the returned structure)

**Tree scope**:
The part of a vault tree a read returns: the folder it starts from, how far below that it descends, and whether notes appear at all. Distinct from vault scope, which selects vaults rather than content; a tree read declares both. A tree scope naming a folder the vault does not have is refused, never answered with an empty folder.
_Avoid_: Vault scope, path filter, subtree filter

**Aggregated view**:
A combined view of results from multiple vaults that preserves each result's
vault-qualified identity. It does not merge vaults or create cross-vault links.
_Avoid_: Merged vault, unified vault

**Vault collection**:
The persistent set of vaults connected to one Hatchdoor instance and managed
from Hatchdoor itself. Removing an entry disconnects the vault without deleting
its local files or remote repository.
_Avoid_: Vault layer

**Removed Vault**:
A vault somebody disconnected from Hatchdoor from 3.0 on. Nobody can open it, its files are where they were, and an admin can bring it back with its owner and settings, delete its files, or, when its folder is gone, take it off the list.
_Avoid_: Deleted vault (its files are still there), disabled vault (that one is still in the collection)

**Vault definition**:
The configuration that connects a vault to Hatchdoor, including its local
location and optional Git backing. Definitions persist in the instance vault
collection and are managed through the UI or authenticated MCP.
_Avoid_: Vault settings

**Vault source**:
The way Hatchdoor obtains a vault's local Markdown directory: a local directory,
an existing Git checkout, or a managed Git checkout cloned from a remote.
_Avoid_: Remote vault, Git repository as vault

**Vault mount**:
The one folder on the server under which Hatchdoor looks for folders to turn into vaults, set by the operator when Hatchdoor is installed. The folder picker lists what is under it and can make a new, empty folder there; Hatchdoor lists nothing outside it, and from 3.0 makes folders elsewhere only inside a home folder. A vault added by typing its path, or cloned by Hatchdoor from a Git remote, may live elsewhere. The mount may itself be one vault, or a parent folder holding several.
_Avoid_: Vault root (that is one vault's own top folder), data folder, notes folder

**State folder**:
The folder on the server where an instance keeps the records it cannot rebuild from the notes: the list of its Vaults, its settings, and, from 3.0, its people, groups, grants, agent keys and activity record. It holds secrets, is backed up together with the notes, and may hold no Vault except one Hatchdoor cloned into it from a Git address. Distinct from the cache folder, whose search data Hatchdoor rebuilds and which may be deleted.
_Avoid_: Data folder, config folder, database

**Degraded vault**:
A usable local vault with an impaired supporting capability, such as Git
synchronization or indexing. The impairment is reported explicitly without
locking away otherwise available local content.
_Avoid_: Unavailable vault, broken vault

**Layer**:
A named classification of content within one vault. A vault contains layers;
the collection of vaults is not itself another layer.
_Avoid_: Vault layer

**Index turn**:
One unit of background indexing work for exactly one vault, requested through the shared work coordinator by the file watcher, a settings change, a manual rebuild, or activation. It scans that vault's Markdown, builds a candidate snapshot, and publishes it in two passes: structure first, so browsing does not wait, then vectors. Index turns share one lane across the whole instance, so only one vault indexes at a time, and a vault occupies at most one position in it, so repeated requests coalesce into the next turn. A long turn pauses when another vault is waiting to index, keeps the embedding progress it has made, and resumes from it when its vault's turn comes round again; the vault is meanwhile waiting for its turn.
_Avoid_: Reindex, rebuild, refresh (when meant instance-wide)

**Search model**:
The model that turns each note and each search into the numbers meaning search compares. It is either built in (downloaded and run by Hatchdoor) or an external search model. An instance uses one at a time, and changing it rebuilds every Vault's index.
_Avoid_: Embedder, embedding provider (in user-facing text)

**External search model**:
A search model running on another server, named by the operator in the environment, that Hatchdoor sends note text and search queries to. Hatchdoor does not vouch for its search quality.
_Avoid_: Remote model, provider, custom model

**Git turn**:
One unit of background Git work for exactly one vault, requested through the same work coordinator by the managed-Git scheduler, a manual sync or retry, or activation, and run under that vault's mutation lock. Git turns, commit turns and recovery turns have their own lane and never wait for an Index turn: up to four vaults run them at once, each vault one turn at a time. On its own vault a Git turn waits only while an Index turn is reading notes, because both take the mutation lock. The vault source and Git mode select the operation: acquire or reuse and synchronise a managed checkout, synchronise an existing checkout with its remote, or commit local history.
_Avoid_: Sync task, git sync, debounce (when meant instance-wide)

**Recovery branch**:
The branch on a vault's remote that holds the vault's side of a sync conflict, published only when an operator asks, so the conflict can be resolved on the Git host. There is one per vault; the vault's configured branch is never it.
_Avoid_: Conflict branch, backup branch, rescue branch

**Slug**:
A note's address within one vault: a short lowercase form of its name, unique in that vault, by which browsers and agents ask for the note. Unlike a Vault ID it is derived rather than assigned, so renaming a note moves its address.
_Avoid_: Note ID, permalink, handle, key

**Note link**:
A reference from one note to another, written either as a wikilink (`[[Title]]`) or as a Markdown link whose target is a `.md` path. Both forms are the same thing: each navigates, and each counts toward backlinks, the Links panel, the graph, and statistics. A Markdown link to anything that is not a `.md` file is an attachment reference or an external link, never a note link.
_Avoid_: Wikilink (when meant to cover both forms), internal link

**Link style**:
The form a vault writes new note links and attachment embeds in, either wikilinks or Markdown links, and for Markdown links the path form (relative, from the vault root, or shortest). It belongs to the vault and is read from it, never chosen in Hatchdoor: Obsidian's recorded setting when the vault has one, otherwise the form most of the vault's links already use.
_Avoid_: Link format, link mode, link preference

**Note property**:
A labelled fact in one note's frontmatter, such as a price or a renewal date. Distinct from the frontmatter block itself, which is where properties live; a query tests properties, not the block.
_Avoid_: Field, attribute, metadata

**Created date**:
The day a note first came into existence in its vault. It is fixed once known: renaming, moving, or editing a note never changes it, and neither does copying or restoring the vault. A date the author states in the note's `created` property is authoritative; only when there is none, or it cannot be read as a date, is the created date inferred, from the vault's history if it has one and otherwise from the file. The Stats page's "Notes created" chart counts notes by created date. Distinct from modification time, which records the last change to the file and is what the recently-modified lists follow.
_Avoid_: Birth time, ctime, first-seen date

**Query**:
A request for the notes whose properties, tags, or path satisfy stated conditions. A query selects: a note either qualifies or it does not, and the notes come back in a stable order. Distinct from a search, which finds notes by meaning and ranks them by how well they match.
_Avoid_: Search, filter, lookup

**Saved query**:
A query stored inside a note rather than supplied by a caller, evaluated against that note's own vault each time the note is read. Its meaning does not vary by caller or by scope, which is the reason it exists. A note may hold several; each may carry a name, unique within that note, by which it is addressed from outside.
_Avoid_: Base, view, aggregator note, dashboard

**Query result**:
The notes a query selects, projected as rows carrying the properties the query asked for. Derived state: recomputed on demand and never written into a note. A saved query's result is not vault content, so it is absent from search, backlinks, statistics, and the graph.
_Avoid_: Computed content, rendered note

**Section**:
A heading and everything under it up to the next heading of the same or a higher level, heading line included and subsections included. A heading starts after frontmatter with at most three leading spaces and no leading tab. A hash line inside fenced or indented code opens no section. It is the unit `replace_section` writes and `get_note_section` reads, by one shared rule. The frontmatter block and the text before the first heading are not sections.
_Avoid_: Block, part, chapter

**Heading path**:
The chain of headings above and including a heading, each without its `#` characters, joined with ` > `. It names a section when a heading's text alone is not unique in the note. A search hit carries one built from the first three heading levels.
_Avoid_: Breadcrumb, anchor

**Text match**:
A request for every note whose text contains a given literal string. A text match selects: a note either contains the string or it does not, each matching note reports how many times, and the notes come back in a stable order. It covers the whole of a note as written, in every layer. Distinct from a search, which ranks by relevance and may return notes that contain none of the words asked for, and from a query, which tests a note's properties, tags, or path rather than its text.
_Avoid_: Exact search, keyword search, grep, literal query

**Transfer link**:
A short-lived address, handed to an agent by an authenticated call, that lets whoever holds it download one attachment or upload one file to one named location, without the agent's own token. It is narrower than the token that produced it: one file, one direction, a few minutes.
_Avoid_: Presigned URL, signed URL, download URL (when meant as the credentialed link)

**Origin**:
Where a write came into a vault from, recorded with the change when the vault is Git-backed. It has four values: `web` for a write made through the web interface, `mcp/<name>` for a write made by an agent that gave a name, `mcp` for a write made by an agent that gave none, and `unknown` for a change Hatchdoor has no record of making, such as an edit made directly in the vault's folder. An origin is a label, not proof: an agent chooses its own name.
_Avoid_: Actor, author, identity (an origin cannot say who made a change). Not the web address a request arrived on, which is a request's origin and a different thing.

**Link preview**:
The title, short description and picture a chat app or search engine shows for a shared Hatchdoor address, read from tags in the page the server returns. Only a demo instance sends one. A note address previews that note's title and its description, which is the note's `description` property or else its opening words; every other address previews Hatchdoor itself. The picture is the same for every address.
_Avoid_: Unfurl, social card, Open Graph (when meant as the preview itself)

**Usage report**:
The small report an instance sends once a day, only when its operator has turned it on, saying what the install runs on and which parts of Hatchdoor it uses. It is telemetry and is called that. Every value is a fixed word, a yes or no, or a range, and none describes a note.
_Avoid_: Analytics, statistics, phone-home, diagnostics

**Install ID**:
The random identifier a usage report carries so that reports from one instance count as one install. It exists only while the usage report is on, is derived from nothing on the machine, and is replaced by a new one each time the report is turned off and on again. Distinct from a Vault ID, which never leaves the instance.
_Avoid_: Instance ID, device ID, user ID

### People and access (planned for 3.0)

**Person**:
Someone who uses an instance under their own sign-in, with agents of their own. A person reaches only the Vaults they own or have been granted, on their own or through a group. Every instance has at least one person, and someone who uses an instance alone is its admin.
_Avoid_: User, account, member (when meant as the human)

**Admin**:
A person who manages the other people on an instance and every Vault on it. An admin reads the Vaults they own or have been granted, like anyone, and can grant themselves any other. An instance has at least one admin, and all its admins have the same powers. Only an admin can add a Vault from a folder that already exists on the server, and the admin who does owns it.
_Avoid_: Superuser, root, owner (an owner holds one Vault, an admin the instance)

**Home folder**:
The folder on the server that belongs to one person, made when that person is added. A person who is not an admin adds Vaults only inside it, either empty under a name they choose or cloned from a Git address, and never points Hatchdoor at any other folder. It is named after the sign-in name the person was added under and keeps that name if the person is renamed.
_Avoid_: Personal Vault (a home folder holds Vaults, it is not one), user directory

**People folder**:
The one folder on the server that holds every home folder, set by the operator and kept apart from the Vault mount and from the state folder. An instance without one still runs, but only an admin can add a Vault to it.
_Avoid_: Users folder, home (a home folder is one person's)

**Owner**:
The person a Vault belongs to: the one who added it, or the one an admin gave it to. It is recorded, not read off the folder the Vault sits in. After an update from 2.x the first admin owns every Vault already there. The owner and the admin decide who else is granted that Vault. A Vault whose owner was removed has no owner, and any admin manages it.
_Avoid_: Creator, author

**Grant**:
Access to one whole Vault given to one person or one group, at one of two levels: read, or read and write. A person granted the same Vault more than once, on their own and through groups, holds the highest of those levels. A grant never lets its holder share the Vault or change its settings; those stay with the owner and the admin.
_Avoid_: Permission, share, role, ACL

**Group**:
A named list of people, kept by the admins, that a Vault can be granted to. A person in a group holds every grant the group holds, for as long as they are in it. A group lists people only, never another group. It owns no Vault and makes nobody an admin.
_Avoid_: Team, role, circle, member (say a person in the group)

**Sign-in name**:
The short name a person types, with their password, to sign in to an instance. The admin who adds the person picks it. It is not an email address, and an instance asks for none. A sign-in name that was ever used to sign in to an instance is never given to another person, so it always means the same one.
_Avoid_: Username, login, handle, email

**Outside sign-in service**:
A separate program, run by whoever runs the instance, where people sign in once for several apps and which then vouches for them to Hatchdoor. An admin may connect one to an instance. It lets in only people an admin has already added, and a person who uses it needs no password of their own on the instance. It says who someone is and can ask the instance to sign them out, and nothing more: groups, admins and sign-in names are kept on the instance, and a person removed at the service is still a person on the instance.
_Avoid_: Identity provider, IdP, SSO provider, OIDC provider, external login

**Tie**:
The lasting link between one person and one account at the outside sign-in service, made once by the person signing in there. It belongs to the service it was made with and opens nothing for any other, so it waits unused while that service is not the one connected. One account is tied to one person at most. The person or an admin can remove it.
_Avoid_: Linked account, connection, mapping, federated identity

**Way in**:
How a person signs in: their password, or their tie to the outside sign-in service. A person gets their first one when they open their invite link, and can never remove their own last one.
_Avoid_: Credential, login method, authentication factor (the second step is not a way in)

**One-time link**:
An address that lets whoever opens it choose how they sign in, once, before it expires. A setup link makes the first admin of an instance that has no people yet. An invite link is made when an admin adds a person, and the admin passes it on to them. A reset link is made for a person who can no longer sign in, by an admin or by a command run on the server.
_Avoid_: Magic link, activation code, temporary password, recovery link, token

**Second step**:
What a person gives after their password to finish signing in: a six-digit code from an authenticator app. Every person has one unless an admin has let the people who are not admins choose, and an admin always has one. Signing in through the outside sign-in service with a passkey, or with that service's own second step, counts as having given it.
_Avoid_: 2FA, MFA, two-factor, TOTP, one-time password

**Sign-in**:
One browser or device signed in as a person, from the moment they sign in until it ends: when they sign out, when its time runs out, or when the person or an admin ends it from elsewhere. A person sees their sign-ins as a list of devices.
_Avoid_: Session, login, token, cookie

**Trusted proxy**:
A program in front of an instance, such as a reverse proxy or a tunnel, that an admin has named so the instance believes what it reports about each request: the address it arrives from and whether it used HTTPS. An instance with none named believes nothing a request says about where it comes from.
_Avoid_: Real IP, forwarded headers, proxy trust

**Agent key**:
A secret a person makes on an instance and pastes into one agent app, so that the agent's requests count as that person's. Each key has a name, a key level and the Vaults it reaches: every Vault its person can reach, or the ones the person picked. A key never reaches further than its person. It stops working when it is cancelled, when its end date passes, or when its person is removed.
_Avoid_: API key, token, MCP token (the one shared secret before 3.0), password

**Key level**:
How much an agent key lets its agent do. There are four, each including the one before: read, read and write, manage, and admin. The first two match a grant's two levels. Manage adds what a Vault's owner can do, on the Vaults the key's person owns. On any Vault a key acts at the lower of its own level and what its person holds there.
_Avoid_: Scope (a Vault scope is which Vaults a read covers), permission, role

**Admin key**:
An agent key at the admin level, which only an admin can make and which always has an end date. Its agent can add and remove people, keep the groups, share any Vault, help people who are not admins with their sign-in and their keys, and keep the other keys of the admin it works for. It cannot change who is an admin, an admin's sign-in, any admin key, a key of another admin, or how the instance signs people in and protects itself.
_Avoid_: Root key, master key, service account

**Carried-over key**:
The agent key an instance makes from its one shared MCP token when it is updated from 2.x, so that the agents holding that token keep working. It belongs to the first admin, ends 30 days after the update, and can be cut short but never extended. Every agent that held the token uses it, so the instance cannot tell them apart, and a change made through it has the key alone as its actor.
_Avoid_: Legacy token, old token, shared key

**Actor**:
Who an instance knows made a change: the person, and the agent key as well when one of their agents made it. It is written with the names as they were on the day of the change. Distinct from an origin, which is the label a write arrived under and proves nothing.
_Avoid_: Author (a Git commit's author is the Vault's commit identity), user, origin, identity

**Activity record**:
The lasting record an instance keeps of actions that are not note edits, such as sharing a Vault, changing its Git settings, adding a person or making an agent key, each with its actor. An admin reads all of it, an owner the entries about their own Vaults, and a person the entries about themselves. A note edit is recorded in its Vault's Git history instead, when the Vault has one.
_Avoid_: Audit log, activity feed, event log, history (a Vault's history is its Git history)

**Demo instance** (working name):
An instance its operator has switched, on the server, to be open to anyone without signing in. Nobody signs in to it and nothing in it can be changed. What it shows depends on its demo person: with one, the whole app as that person sees it, and with none, the notes of its Vaults and nothing else. It is the one kind of instance that may have no people.
_Avoid_: Public instance, read-only mode, showcase

**Visitor** (working name):
Someone who reaches an instance and is not signed in. On a demo instance a visitor sees what the demo person sees. On any other instance a visitor gets the sign-in page and the manual, and no Vault.
_Avoid_: Guest, anonymous user, public user

**Demo person** (working name):
The one person on file whose view every visitor of a demo instance gets, picked by an admin. Visitors see that person's Vaults, settings and agent keys and can change none of them. The people a demo instance shows are ordinary people with invented names, and the demo person is one of them.
_Avoid_: Demo account, persona, guest, stand-in
