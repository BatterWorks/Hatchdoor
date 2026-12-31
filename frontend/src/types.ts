import type { OnADemo } from "./lib/visiting";

// A Vault's immutable identity: a canonical UUID string. Never a display
// name — names are editable and not unique (docs/migrations/vault-scoped-clients.md).
export type VaultId = string;

// One Vault ID, or the literal "all" for every enabled Vault. Collection
// reads take a VaultScope; exact reads and mutations always take one VaultId.
export type VaultScope = VaultId | "all";

/** The stable `/api/v1/vaults/**` error body: `{code, message, vault_id?, retryable}`.
 * `code` is branched on; `message` is for people and may change. */
export type VaultApiError = {
  code: string;
  message: string;
  vault_id?: VaultId;
  retryable: boolean;
};

export type VaultParticipantState =
  | "fresh"
  | "stale"
  /** Rows are current but carry no vectors yet, so this Vault contributed
   * nothing to a semantic search. Browsing, keyword and tag search are
   * unaffected and report `fresh`. */
  | "not_searchable"
  | "unavailable";

export type VaultReadError = {
  code: string;
  message: string;
  vault_id: VaultId | null;
  retryable: boolean;
};

export type VaultParticipant = {
  vault_id: VaultId;
  vault_name: string;
  state: VaultParticipantState;
  error?: VaultReadError;
};

/** The shared one-or-all collection-read envelope every `{scope}` route
 * responds with. `partial` is true when any participant isn't `fresh`. */
export type VaultReadProjection<T> = {
  scope: string;
  collection_revision: number;
  partial: boolean;
  participants: VaultParticipant[];
  data: T;
};

export type VaultRuntimeErrorDetail =
  | { kind: "affected_paths"; paths: string[]; total: number }
  | { kind: "local_commits_ahead"; ahead: number }
  /** With `vault_path_unavailable`: a managed Git Vault's repository is
   * downloaded, and the folder it is kept in is not there. */
  | { kind: "not_in_checkout" };

export type VaultRuntimeError = {
  code: string;
  /** A public demo leaves it out, as it can name a folder or an address. */
  message?: string;
  retryable: boolean;
  detail?: VaultRuntimeErrorDetail;
};

export type VaultCapabilities = {
  browse: boolean;
  search: boolean;
  mutate: boolean;
  pull: boolean;
  push: boolean;
  retry: boolean;
  /** Whether this Vault makes local Git commits of its own: Local history,
   * or Two-way, whose commit needs no remote. Derived from the Vault's
   * definition rather than its current status, unlike `pull` and `push`, so
   * the Git console keeps labelling its action the same way while the Vault
   * is failing. */
  commit: boolean;
  /** Whether this Vault has a remote to synchronise with. What separates a
   * console offering **Sync now** from one that can only offer **Commit
   * now**. */
  sync: boolean;
  /** Whether this Vault's side of a sync conflict can be published to its
   * recovery branch now: a Two-way Vault whose Git status reports
   * `managed_git_conflict` (ADR-30). */
  publish_recovery: boolean;
};

/** The outcome of the latest request to publish a Vault's side of a sync
 * conflict to its recovery branch (ADR-30). A refusal keeps the earlier
 * publication's fields, since that branch still stands on the remote. */
export type RecoveryBranchStatus = {
  branch?: string;
  published_commit?: string;
  conflicting_commit?: string;
  published_at?: string;
  error?: VaultRuntimeError;
};

/** How a git-backed Vault's history is kept: local commits only, or synced
 * against a remote (`src/vault_registry.rs`'s `VaultGitMode`). Excluded from
 * source identity, so switching it needs no disable/confirm round trip. */
export type VaultGitMode = "local_history" | "pull_only" | "two_way";

/** A Vault's origin, discriminated on `type` (`src/vault_registry.rs`'s
 * `#[serde(tag = "type")] VaultSource`). Never carries credentials — those
 * live behind `credential_configured` on `VaultSummary` instead. The folder is
 * there for an admin only, and an edit without it means the same one (ADR-60). */
export type VaultSource = OnADemo &
  (
    | { type: "local"; path?: string }
    | {
        type: "existing_git";
        repository_path?: string;
        repository_url?: string;
        branch?: string;
        vault_subdirectory?: string;
        mode: VaultGitMode;
        poll_interval_secs: number;
      }
    | {
        type: "managed_git";
        /** A public demo leaves it out. */
        repository_url?: string;
        branch?: string;
        vault_subdirectory?: string;
        mode: VaultGitMode;
        poll_interval_secs: number;
      }
  );

/** One Vault's discovery entry from `GET /api/v1/vaults`. The four status
 * fields are independent — a Vault can be `activation: "active"` and
 * `git: "unavailable"` at once. There is no single unified condition field. */
export type VaultSummary = {
  vault_id: VaultId;
  name: string;
  enabled: boolean;
  /** The non-secret Vault source definition from discovery. */
  source?: VaultSource;
  /** Whether Hatchdoor downloaded it from Git into a home folder itself. Its
   * source is an `existing_git` one. */
  downloaded?: boolean;
  exclude_patterns: string[];
  credential_configured: boolean;
  archive_folder?: string;
  commit_identity?: { name: string; email: string };
  activation: "active" | "disabled" | "unavailable";
  local_content: "read_write" | "read_only" | "unavailable";
  search: "unavailable" | "indexing" | "browsable" | "ready" | "stale";
  /** Where this Vault's indexing stands in the instance-wide queue (ADR-35):
   * `running`, or `waiting` while it is queued behind another Vault's or
   * paused part-way to let one through. Independent of `search`, which says
   * what the Vault answers meanwhile. Absent when nothing is queued. */
  index_turn?: "running" | "waiting";
  git: "disabled" | "pending" | "ready" | "unavailable";
  /** When this Vault's last scheduled or manual Git turn finished, RFC 3339
   * UTC — whether it succeeded or failed, so read it with `git` rather than
   * as a successful sync. Absent for a Vault with no remote to poll, one
   * that has not completed a turn yet, and on a demo with nobody picked. */
  last_checked_at?: string;
  /** When this Vault's next scheduled Git turn is due, RFC 3339 UTC. Present
   * for every Vault with a remote to poll, including one that has never
   * completed a turn — it is due immediately, not unscheduled. Absent for a
   * Vault with no remote, and on a demo with nobody picked. */
  next_attempt_at?: string;
  watcher: "running" | "disabled" | "unavailable";
  capabilities: VaultCapabilities;
  activation_error?: VaultRuntimeError;
  search_error?: VaultRuntimeError;
  git_error?: VaultRuntimeError;
  watcher_error?: VaultRuntimeError;
  /** Absent until a recovery branch is requested, once the conflict clears,
   * and on a demo with nobody picked. */
  recovery_branch?: RecoveryBranchStatus;
  /** The form this Vault writes new note links and embeds in (ADR-33), read
   * from the Vault on every listing. Absent when the Vault cannot be read and
   * on a demo with nobody picked; treat absent as `"wikilink"`. */
  link_style?: LinkStyle;
  /** The path form a Markdown link takes in this Vault. */
  link_path_form?: LinkPathForm;
  /** Who can open this Vault, and what the reader can do with it (ADR-59).
   * Absent on a demo with nobody picked. */
  access?: VaultAccess;
};

/** What a grant lets its holder do. */
export type GrantLevel = "read" | "read_write";

export type AccessPerson = {
  person_id: string;
  sign_in_name: string;
  /** Whether it is the reader. */
  you: boolean;
};

export type PersonWithAccess = AccessPerson & {
  /** Whether they have signed in yet. */
  joined: boolean;
};

export type PersonGrant = PersonWithAccess & { level: GrantLevel };

/** A share with everyone who is in a group. */
export type GroupGrant = {
  group_id: string;
  name: string;
  level: GrantLevel;
  people: PersonWithAccess[];
};

export type Grant = PersonGrant | GroupGrant;

export type VaultAccess = {
  /** What the reader can do with the notes by the highest of their routes,
   * absent when nothing. */
  level?: "owner" | GrantLevel;
  /** Whether the reader shares, renames and removes it. */
  manages: boolean;
  /** Absent once the owner was removed: the admins look after it. */
  owner?: AccessPerson;
  shared_with: Grant[];
};

export type LinkStyle = "wikilink" | "markdown";
export type LinkPathForm = "relative" | "absolute" | "shortest";

export type VaultRegistryRecovery = {
  code: "vault_registry_recovery_required";
  kind: "corrupt" | "unsupported_schema" | "future_schema";
  message: string;
};

export type VaultDiscoveryResponse = {
  registry_revision?: number;
  collection_revision: number;
  vaults: VaultSummary[];
  /** For an admin only: the Vaults they manage and cannot read. */
  unreadable_vaults?: VaultSummary[];
  recovery?: VaultRegistryRecovery;
  demo_mode: boolean;
};

/** A folder exactly as `GET /api/v1/vaults/{scope}/tree` sends it.
 *
 * `note_count` is the notes held directly in this folder, excluding its
 * subfolders, and `truncated` marks a folder the server declined to expand.
 * Neither is used here — the explorer draws the whole tree — but they are part
 * of the payload and typed so nothing silently assumes they are absent. */
export type WireExplorerFolder = {
  name: string;
  note_count: number;
  truncated?: boolean;
  folders: WireExplorerFolder[];
  notes: WireExplorerNote[];
  /** The folder's Obsidian canvases, which the explorer lists as downloads
   * (ADR-53). Left out of the payload when the folder has none. */
  files?: WireExplorerFile[];
};

/** A listed file that is not a note. `relative_path` is the Vault-relative
 * path the asset route serves it at. */
export type WireExplorerFile = {
  name: string;
  relative_path: string;
};

/** A note as the tree sends it: not vault-qualified, because the enclosing
 * `WireVaultTree` already names the vault (#192). */
export type WireExplorerNote = {
  title: string;
  slug: string;
};

/** One participating Vault's tree, as returned (grouped, never merged) by
 * `GET /api/v1/vaults/{scope}/tree`. */
export type WireVaultTree = {
  vault_id: VaultId;
  vault_name: string;
  tree: WireExplorerFolder;
};

/** A folder as the app carries it, once each note has been stamped with the
 * vault of the tree it arrived in. The grouping is lost the moment trees are
 * merged or flattened, so the attribution happens on arrival rather than being
 * rethreaded through every component that renders a note. */
export type ExplorerFolder = {
  name: string;
  folders: ExplorerFolder[];
  notes: ExplorerNote[];
  /** Absent when the folder holds no listed file. */
  files?: ExplorerFile[];
};

/** A listed file stamped with its Vault, like `ExplorerNote`. */
export type ExplorerFile = {
  vault_id: VaultId;
  name: string;
  relative_path: string;
};

export type ExplorerNote = {
  vault_id: VaultId;
  title: string;
  slug: string;
};

export type VaultTree = {
  vault_id: VaultId;
  vault_name: string;
  tree: ExplorerFolder;
};

export type Note = {
  title: string;
  slug: string;
  relative_path: string;
  content: string;
  content_hash: string;
  layer: string | null;
  /** `null` when the note's frontmatter does not parse (#521). */
  metadata?: NoteMetadata | null;
};

export type NoteMetadata = {
  tags: string[];
  aliases: string[];
  properties: Record<string, unknown>;
};

/** `GET /api/v1/vaults/{vault_id}/notes/{slug}` — `note` stays nested,
 * `vault_id` is its sibling, not a field on `Note` itself. */
export type VaultQualifiedNote = {
  vault_id: VaultId;
  note: Note;
  /** The note's saved queries by name, never evaluated (#277). The page
   * fetches rows from `.../saved-queries` instead. */
  saved_queries: SavedQuerySummary[];
};

/** One fenced `base` block in a note; `name` is null when it has no usable
 * `hatchdoor-query` marker. */
export type SavedQuerySummary = {
  name: string | null;
};

export type NoteLink = {
  title: string;
  slug: string;
  relative_path: string;
  layer: string | null;
};

export type VaultQualifiedNoteLink = {
  vault_id: VaultId;
  link: NoteLink;
};

/** `GET /api/v1/vaults/{vault_id}/notes/{slug}/links` — flat, not nested
 * under a `links` key the way the legacy response was. */
export type VaultQualifiedLinks = {
  vault_id: VaultId;
  outgoing: VaultQualifiedNoteLink[];
  backlinks: VaultQualifiedNoteLink[];
};

/** The local, unwrapped shape `VaultQualifiedLinks` is flattened into after a
 * fetch — every entry's `vault_id` is always the note's own (cross-Vault
 * backlinks are ruled out by #62), so callers that already know which Vault
 * they're reading don't carry it a second time per link. */
export type NoteLinks = {
  outgoing: NoteLink[];
  backlinks: NoteLink[];
};

export type WriteCapabilities = {
  vault_id: VaultId;
  enabled: boolean;
  /** Whether this Vault's filesystem can commit a note save as one atomic
   * swap. `false` means saves work but through a check-then-replace path an
   * outside editor can race; `null` means the filesystem could not be asked.
   * It answers for the filesystem, not for whether this Vault is writable. */
  atomic_compare_and_swap: boolean | null;
  /** Zero-based index of the swap warning in warnings, or null if absent.
   * Older servers omit this field. */
  atomic_swap_warning_index?: number | null;
  warnings: string[];
};

export type WriteOutcome = {
  vault_id: VaultId;
  ok: boolean;
  slug: string | null;
  relative_path: string | null;
  content_hash: string | null;
  quality_warnings: string[];
  rewritten_notes: number;
  moved_assets: number;
  trashed_path: string | null;
  layer: string | null;
};

export type AttachmentOutcome = {
  vault_id: VaultId;
  ok: boolean;
  attachment: {
    relative_path: string;
    size_bytes: number;
    content_hash: string;
    layer: string | null;
  };
  rewritten_notes: number;
  trashed_path: string | null;
  cleanup_warning: string | null;
};

export type ActiveNoteMeta = {
  vaultId: VaultId;
  title: string;
  slug: string;
  relativePath: string;
  exportContent?: string;
  contentHash?: string;
};

export type RecentNote = ActiveNoteMeta & {
  viewedAt: number;
};

/** `GET /api/v1/vaults/{scope}/recent` — flattened across Vaults, each row
 * individually carrying its own `vault_id`. Powers both the server-tracked
 * "recently changed" panel and (unrelated) the client-tracked "recently
 * viewed" list is `RecentNote` above, not this type. */
export type ModifiedNote = {
  vault_id: VaultId;
  title: string;
  slug: string;
  relative_path: string;
  mtime_ns: number;
};

/** The `/recent` answer: its rows, and `total`, how many notes the Vaults that
 * answered hold. The rows are the first `limit` of those. */
export type RecentNotesProjection = VaultReadProjection<ModifiedNote[]> & {
  total: number;
};

export type ReadPrefs = {
  fontSize: number;
  lineHeight: number;
  maxWidth: number;
};

export type VaultResolveResponse = {
  vault_id: VaultId;
  slug: string | null;
};

export type VaultResolveBatchResponse = {
  vault_id: VaultId;
  results: Array<{
    target: string;
    slug: string | null;
    archived: boolean;
  }>;
  // Vault-relative asset paths for the request's `asset_targets` (#158).
  // Optional so a response from a server predating asset resolution still
  // parses, leaving embeds on their note-relative reading.
  asset_results?: Array<{
    target: string;
    path: string | null;
  }>;
  // Slugs for the request's `note_link_targets`, Markdown note links resolved
  // by path from the note's folder (ADR-28). Optional so a response from an
  // older server parses, leaving those links on the missing-link affordance.
  note_link_results?: Array<{
    target: string;
    slug: string | null;
    archived: boolean;
  }>;
};

export type TagStat = { tag: string; note_count: number };
export type NoteRef = { title: string; slug: string };
export type NoteWordRef = NoteRef & { word_count: number };
export type LinkedNoteRef = NoteRef & { backlink_count: number };
/**
 * One calendar month of the "Notes created" window: how many notes have their
 * created date in it (#300). `activity_by_month` carries exactly six of these,
 * oldest first, one per calendar month ending at the current UTC month,
 * zero-filled where nobody started a note (#298). Average over the window, not
 * over the entries received.
 */
export type MonthActivity = { month: string; created_count: number };
/**
 * Whether every created date behind the chart came from where it should have.
 * `estimated`: a Git-backed Vault's history is shallow or unreadable, so some
 * notes were dated by their files. `reading`: the history is still being read
 * and asking again shortly will do better.
 */
export type CreatedDateStatus = "complete" | "estimated" | "reading";
export type FolderStat = { folder: string; note_count: number };
export type NoteList = { count: number; notes: NoteRef[] };

/** One Vault's lean statistics from the collection-scope
 * `GET /api/v1/vaults/{scope}/stats` route — `VaultTree`'s sibling in the
 * collection envelope. Powers the sidebar Scope zone's per-Vault note count
 * (#139); too lean to back the Statistics page, which uses `VaultStats`
 * below instead. */
export type VaultStatistics = {
  vault_id: VaultId;
  vault_name: string;
  note_count: number;
  tag_count: number;
  link_count: number;
  vault_size_bytes: number;
};

/** The rich, exact single-Vault report from
 * `GET /api/v1/vaults/{vault_id}/stats/detail`. Never `all` — this is an
 * exact read, like `notes/{slug}`, not a `{scope}` collection read. The
 * frozen `{scope}/stats` collection route intentionally returns only lean
 * counts (`VaultStatistics`, see `VaultTree`'s sibling in the collection
 * envelope) and cannot back this page. */
export type VaultStats = {
  note_count: number;
  word_count: number;
  tag_count: number;
  link_count: number;
  image_count: number;
  avg_word_count: number;
  vault_size_bytes: number;
  total_outgoing_links: number;
  total_backlinks: number;
  top_tags: TagStat[];
  most_linked: LinkedNoteRef[];
  activity_by_month: MonthActivity[];
  created_date_status: CreatedDateStatus;
  notes_per_folder: FolderStat[];
  longest_notes: NoteWordRef[];
  shortest_notes: NoteWordRef[];
  orphan_notes: NoteRef[];
  no_tag_notes: NoteRef[];
  modified_this_week: NoteList;
  modified_this_month: NoteList;
};

/** `GET /api/v1/vaults/{vault_id}/stats/detail`'s response — `stats` nests,
 * mirroring `VaultQualifiedNote`, not a flat merge. */
export type VaultQualifiedStats = {
  vault_id: VaultId;
  stats: VaultStats;
};

export type GraphNode = {
  vault_id: VaultId;
  slug: string;
  title: string;
  primary_tag: string | null;
  backlink_count: number;
};
export type GraphEdge = {
  vault_id: VaultId;
  source_slug: string;
  target_slug: string;
};

/** One participating Vault's graph component, as returned (grouped, edges
 * never crossing Vaults) by `GET /api/v1/vaults/{scope}/graph`. */
export type VaultGraph = {
  vault_id: VaultId;
  vault_name: string;
  nodes: GraphNode[];
  edges: GraphEdge[];
};

export type GraphData = { nodes: GraphNode[]; edges: GraphEdge[] };

export type MermaidApi = {
  initialize: (config: {
    startOnLoad: boolean;
    securityLevel: "strict";
    theme?: string;
    fontFamily?: string;
    themeVariables?: {
      fontFamily?: string;
    };
  }) => void;
  render: (id: string, chart: string) => Promise<{ svg: string }>;
};

/** The last MCP client that called a tool, from the settings response (#426).
 * `connected_at` is RFC 3339. Only the name and time are ever recorded. */
export type LastAgentConnection = {
  name: string;
  connected_at: string;
};

/** The external search model the operator named in `.env` (ADR-56), as
 * Settings shows it: its name, its address and the note that its quality is
 * not vouched for. Never the key. */
export type ExternalSearchModel = {
  model: string;
  /** A public demo leaves it out. */
  address?: string;
  note: string;
};

/** How many Markdown notes a folder holds, counted recursively. `at_least`
 * means counting stopped early (a cap or the time budget) and the real
 * number is higher. */
export type FolderNoteCount = { count: number; at_least: boolean };

/** The registered Vault rooted exactly at a listed folder. */
export type FolderVaultRef = { vault_id: string; name: string };

/** One folder in a `GET /api/v1/folders` answer (#429, ADR-41), and the
 * whole answer of `POST /api/v1/folders` (#494, ADR-44). `path` is relative
 * to the Vault mount, `/`-separated. */
export type FolderListingEntry = {
  name: string;
  path: string;
  markdown: FolderNoteCount;
  vault: FolderVaultRef | null;
  has_subfolders: boolean;
};

/** `GET /api/v1/folders?path=<relative>`: one folder under the Vault mount
 * and its immediate subfolders. `root` is the mount's absolute path (#430);
 * joined with a `path` it is what `POST /api/v1/vaults` takes. */
export type FolderListing = {
  root: string;
  root_found: boolean;
  path: string;
  markdown: FolderNoteCount;
  vault: FolderVaultRef | null;
  folders: FolderListingEntry[];
  skipped_invalid_names: number;
};
