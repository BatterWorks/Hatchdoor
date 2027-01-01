# Hatchdoor Module Map

## Purpose

This map defines collaboration boundaries for humans and coding agents. It
describes the repository as it exists today; it does not imply that every
listed boundary should become a package, crate, or feature directory.

Use this map together with
[`domain-collaboration-plan.md`](domain-collaboration-plan.md). A work
packet narrows this catalog to one task and declares any exceptions before work
starts.

## Boundary vocabulary

- **Owned paths:** implementation a module owner may change freely within the
  task.
- **Public contract:** the supported names, serialized shapes, or behavior that
  collaborators should rely on outside the module. This is narrower than every
  symbol that happens to be technically `pub` in Rust; current visibility does
  not enforce every documented boundary.
- **Coordination paths:** shared or composition files that may change only when
  the work packet lists them.
- **Consumed dependencies:** modules this boundary may call but does not own.
- **Invariant:** behavior that must remain true, usually backed by an ADR.

“Owner” means the owner of a work packet, not a permanent person or team.
Shared and composition files have no default task owner.

## Change rules

1. Internal changes may stay inside owned paths when the public contract and
   invariants do not change.
2. Public-contract changes must be declared and list affected consumers.
3. Coordination files are not implicitly writable because a module imports
   them.
4. Adapter code must not absorb domain behavior merely to avoid coordinating
   with the domain.
5. A full-stack feature can span multiple boundaries, but its work packet must
   enumerate each boundary and integration point.
6. When this map and the code disagree, stop and update the map or the work
   packet before expanding the diff.

## When to update this map

Update this map in the same change when:

- a production file is added, moved, or deleted;
- a file's owner, boundary kind, or shared/composition status changes;
- a supported public contract or invariant changes;
- a cross-module consumer, dependency, or coordination path is added or
  removed;
- the focused validation for a boundary changes.

Do not update the map for an ordinary internal edit that preserves all of the
above. Structural coverage can be checked mechanically, but contract and
invariant accuracy still require review.

Run the structural check after adding, moving, deleting, or reclassifying
production source files:

```bash
node scripts/check-module-map.mjs
```

The production inventory includes Rust `*.rs` files except standalone
`tests.rs`, plus frontend `*.ts`, `*.tsx`, and `*.css` files except
`*.test.ts`, `*.test.tsx`, and `frontend/src/test/**`. Exact assignments outside
that production inventory are still checked for stale paths and duplicates.

## Backend

### Runtime composition

**Kind:** composition/shared.

**Owned paths:** none by default.

**Paths:**

- `src/lib.rs`
- `src/tests.rs` (Linux HTTPS checks across the three outbound clients)
- `src/main.rs`
- `src/server.rs`
- `src/server/test_instance.rs` (tests only)
- `src/app_state.rs`
- `src/arrival.rs`
- `src/demo_answers.rs`
- `src/door.rs`
- `src/clock.rs`
- `src/config.rs`
- `src/startup.rs`
- `src/to_the_end.rs` (work that goes on when its caller hangs up)
- `src/vault_runtime.rs`
- `src/vault_runtime/tests.rs`
- `src/model_setup.rs`
- `src/vault_watcher.rs`

**Contract and responsibility:**

- `lib.rs` exposes the application modules to the main binary and auxiliary
  binaries.
- `main.rs` selects serve, model-prefetch, model-fetch, setup-link
  (`--setup-link`, printed by `server::fresh_setup_link`: the link alone on
  standard output, everything else on standard error), reset-link
  (`--reset-link <sign-in name>`, printed the same way by `server::reset_link`) and
  container-healthcheck modes. Model-fetch (`--fetch-model <gemma|nomic>
  <models dir>`, `model_setup::run_fetch_child`) is the child process model
  setup starts and watches; it is never started by hand.
- `server.rs` is the HTTP composition root: it validates startup posture,
  constructs `AppState`, builds routes, and starts background work. Once a
  built-in model has loaded, `learn_close_match` has it embed Search's
  meaningless strings in the background (#846). It starts
  and joins Vault work execution's signal-driven cache-recovery waiter (#633). An
  instance starts on any address without a credential set (ADR-59). While
  nobody has set it up, `start_instance` offers a setup link once the port is
  bound and logs the name of its file, never the link.
  Per-Vault variables left in the environment
  (`HATCHDOOR_EXCLUDE`, `HATCHDOOR_GIT_*` except the still-live
  `HATCHDOOR_GIT_AUTHOR_NAME`/`_EMAIL`, #687) are named in one startup warning,
  logged right after the settings load and before any startup refusal, followed
  by `vault_migration::stored_retired_settings_warning` naming each retired
  key `settings.json` still stores (#644);
  they no longer hold the instance in a restricted recovery mode (#427), and
  no startup check parses them, so no value of one can stop a start.
- `start_instance` (`server.rs`, #1033) is the one way an instance starts, in
  production and in tests. It takes an `InstanceStart`: the environment
  variables, the models folder, the clock, and the two outside requests
  (`FetchLatest`, `SendReport`). `InstanceStart::from_process` reads the
  process environment once, for `run_server`; only `TZ`
  (`vault_read/query.rs`) and `HF_ENDPOINT` (the model download) are still
  read from the process itself. A refused start is logged and returned as
  `StartRefused`, and `run_server` turns it into exit code 1. The port is
  bound before the router and `start_instance`'s own background tasks are
  made, since both outlive a refusal. `RunningInstance::serve` answers
  requests until `begin_shutdown`, then waits for background work.
- Every served request carries the address of its connection as
  `ConnectInfo<SocketAddr>` (`serve_until_shutdown`). The activity record
  keeps the visitor's address `arrival.rs` makes of it (`handlers::people::CallerOf`).
- `clock.rs` holds `Clock` (`AppState::clock`), the moment for transfer links,
  the update check, the usage report, the last-agent record, setup links and
  sign-ins. Outside tests
  it is the system clock and cannot be set. Its header lists what does not
  read it (rate limits and other waits than the one after wrong guesses, the managed-Git countdown, note dates). A new
  rule with a deadline reads this clock, never `SystemTime::now`.
- `server/test_instance.rs` is the seam for a rule stated from outside:
  `TestInstance::start` over a prepared data folder (`start_indexed` where a
  tool reads Vault content) on a clock the test moves, and `app_from` an
  address, through the one router that holds the web API and `/mcp`.
- `demo_answers.rs` (#1052, ADR-63 decisions 6 and 7) is what a visitor to a demo
  with a demo person reads of the instance itself. Its middleware `marked_alone`
  is layered over every route that answers about the instance, and lets out only
  the fields its lists mark, per route. A field marked hidden is left out and
  named under `hidden_in_a_demo` beside it; one nobody marked is left out
  silently, and a route without marks answers nothing. So a new field in a
  Settings answer needs a decision there before a visitor sees it, and
  the tests in `src/people/tests/demo_person.rs` fail until it has one. Changes never reach it: the
  demo refusals in `server.rs` answer them first.
  Its `without_reasons` is layered over the Vault reads and assets of every demo, with
  somebody picked or nobody, and `handlers/vault_collection_reads.rs` calls its
  `drop_reasons`: a failed read keeps its code and loses its message, which can name a
  folder or the search model's address.
- `AppState` carries shared runtime state. Every field has a production
  reader, and each is one of: collection runtime (`vault_registry`, `vaults`,
  `vault_work`, `managed_git`, `startup_sqlite`, `embedder`,
  `runtime_embedder`, `mcp_tools_changed`), startup or posture
  (`model_setup`, `model_setup_started`,
  `demo_mode`, `demo_analytics`, `startup`), live configuration
  (`runtime_config`), the moment (`clock`), who can sign in (`people`), folder listing (`vault_mount_root`, the configured
  `VAULT_PATH`), instance state (`instance_versions`, the version record
  `start_instance` takes once from `instance_state` after
  `vault_migration::prepare_registry`, with whether the install existed read
  before that step can write a registry, so a refused start records nothing,
  and `agent_connections`, the last MCP client log loaded from the same store, written by `mcp/adapter.rs` and read
  by `settings.rs`), the usage report (`usage_report`, the one owner
  of that section of the same store, which `start_instance` reconciles with the
  setting once at startup, ADR-45), or process lifecycle (`shutdown`).
- `record_web_activity` (ADR-45) is the one middleware that tells the usage
  report a web request arrived. `build_router` layers it inside the sign-in
  check of the route groups that check alone protects (model setup,
  settings, `vaults_v1`, folders and What's new), so it runs only for a
  request that was let in. The asset and attachment routes are left out because the MCP
  token opens them too.
- `door::pass` (`src/door.rs`, #1045) is the outermost middleware inside the
  trace layer, over every route, `/mcp` and the fallback included. It works out
  the request's `Arrival`, which every later reader takes from the extensions,
  refuses plain HTTP from outside the home network (ADR-58 decision 8), and puts
  the browser security headers on every answer (decision 11, #702). It lets
  the health checks from inside the container and the built app's and the
  manual's files through, the files with the request's `Cookie` and
  `Authorization` taken off. A response that already sets a policy (the SVG
  asset's `sandbox`, `handlers/assets.rs`) keeps it with this one appended.
  Scripts may come from files of Hatchdoor's own only, so nothing may put a
  script inside `index.html` or load one from elsewhere. Any frame of Hatchdoor
  is refused, one on Hatchdoor's own pages included, so the frontend must not
  show its own routes or Vault assets in an `<iframe>`, `<object>` or `<embed>`.
- `arrival.rs` (#1045) is the one answer to where a request comes from:
  the visitor's address, whether it used HTTPS and whether it is at home. It
  reads `HATCHDOOR_TRUSTED_PROXY` and `HATCHDOOR_HTTPS_ONLY` from the live
  snapshot, and `start_instance` refuses a value it cannot read. Only the named
  proxy's `X-Forwarded-For` and `X-Forwarded-Proto` count. A transfer
  link's address keeps its own rule (`mcp/adapter.rs`, ADR-34).
- `ShutdownSignal` (`AppState::shutdown`) fires once when the process starts
  shutting down. `server.rs` stops accepting on it, and every response that
  would otherwise stay open forever ends on it: the collection events stream
  in `handlers/vaults.rs` (which also asks every minute whether its sign-in
  still stands, and ends when it does not, #1035), MCP `subscriptions/listen` in `mcp/adapter.rs`, and
  legacy MCP sessions through rmcp's cancellation token in `mcp/routes.rs`.
  Graceful shutdown waits for every open connection, so a new long-lived
  response must end on it too (#353).
- `VaultCollectionRuntime` reconstructs disposable background turns at startup
  and, on process shutdown, stops new work and waits only for active
  background-turn and foreground-mutation safe boundaries.
  `notify_access_changed` (#1039) tells subscribers that who reaches a Vault
  changed, and `changed_since` gives every Vault that moved after a revision, for a
  subscriber who is not told of all of them. `VaultCapabilities::within` narrows a
  Vault's capabilities to what a `people::Reach` allows.
  A `VaultControlBlock` also owns that Vault's `git::WriteLedger`, the one
  per-Vault handle both the mutation core and its Git turn already hold
  (#249). An in-place definition edit rotates the control block, and the
  ledger moves to the replacement alongside `prior_git`: its records describe
  writes already on disk and still uncommitted, so the rotation must not drop
  them. The Vault's `vault::RecentDeletes` (#848) moves with it for the same
  reason: an Undo still on someone's screen must survive a settings edit. It
  also owns the Vault's `git::NoteHistory` (#300), which does not
  move on rotation: a definition edit may point the Vault at another
  repository, so the replacement starts with an empty history cache.
  It also keeps the Vault's built link graph between links reads (#361),
  through `VaultControlBlock::linked_index`. The graph does not move on
  rotation either, so no graph outlives the definition (path, exclude
  patterns) it was scanned under, and a disabled or disconnected Vault's
  revoked block refuses before it reaches the graph. The block subscribes to
  the collection's change channel and drops the graph on any report for its
  Vault, a lagged receiver included. That channel carries both the watcher's
  debounced report of an outside edit and the mutation core's
  `report_write`, sent before a write's response, so a Hatchdoor write shows
  on the next links read and an outside edit once the watcher reports it (up
  to `WATCH_MAX_DEBOUNCE`). A Vault whose watcher is not running, or a
  collection that does not watch, never keeps a graph and builds one per
  links read; replacing a watcher moves an epoch that retires any graph kept
  under the old one.
  It also keeps the `IndexedAssets` (catalogued asset paths and `LayerMap`)
  its latest Index turn scanned (#377), set by the Vault work executor through
  `retain_indexed_assets` and read by `VaultReadCore::asset_on_surface` through
  `indexed_assets`, so a demo's asset check does not walk the Vault per
  request. It does not move on rotation, so it never answers for a different
  path or exclude patterns, and a fresh block has none until its first Index
  turn scans. Unlike the graph it ignores the watcher epoch: a checkout
  cloned again under the same block is answered from the old scan until the
  next Index turn, and a file gone from disk is refused before the check.
  `AppState::vault_registry` and `AppState::vaults` expose the authoritative
  definition store and activated per-Vault control blocks to later shared-core
  adapters. `AppState::vault_work` and
  `AppState::managed_git` expose the same background-work coordinator and
  managed-Git scheduler `start_instance()` wires into the one dispatch loop, so an
  HTTP adapter (`handlers/vaults.rs`) can reconcile a registry mutation into
  live runtime effects and request an immediate Git or Index turn through the
  same coordinator lanes. The same loop dispatches each Index turn through the
  Vault-qualified Markdown scan and disposable snapshot publisher; the
  runtime's watcher intents re-enter that coordinator rather than creating a
  separate indexing path. An Index turn publishes in two passes: a Vault's
  structural rows first (`VaultSearchStatus::Browsable`), then the same Vault
  again once its vectors exist (`Ready`), so browsing does not wait on
  embedding. The structure pass is skipped for a Vault that already has a
  searchable generation, which keeps search answering across a rebuild. A
  long Index turn takes turns with other Vaults (ADR-35): after
  `INDEX_TURN_SLICE` of embedding with another Vault's indexing queued, it
  stops at a chunk boundary, keeps its saved progress, and rejoins the back of
  the indexing lane.
  `AppState::runtime_config` supplies the immutable settings snapshot each
  reindex binds before it starts, including `HATCHDOOR_EMBED_LAYERS` for the
  per-Vault disposable candidate cache. `request_collection_reindex` is the
  collection-lane entry point an indexing-setting save uses: it requests one
  Index turn per active Vault through the same coordinator every other turn
  goes through, adding no second execution lane, and skips disabled Vaults,
  which have no active runtime.
  The one dispatch loop binds each turn's instance-wide Git commit identity
  from that turn's own settings snapshot (`git::config::author_defaults`) rather than
  from a value captured at startup, so a saved `HATCHDOOR_GIT_AUTHOR_NAME` or
  `HATCHDOOR_GIT_AUTHOR_EMAIL` applies to the next Git turn of any Vault
  without its own commit identity, with no restart.
- `AppConfig` is the environment-derived deployment contract and interprets the
  live values from the startup `RuntimeConfig` snapshot. Its process-level
  Vault source is always the local `VAULT_PATH`; Git source identity and Git
  behavior belong only to registry Vault definitions. The removed,
  development-only `HATCHDOOR_VAULT_SOURCE`/`HATCHDOOR_VAULT_GIT_*` family is
  rejected explicitly rather than silently falling back to the local path.
  `HOST` accepts numeric IP literals plus the DNS-free `localhost` alias;
  accepted bracketed or bare IPv6 literals normalize structurally before bind,
  and unsupported hostnames fail with guidance rather than depending on DNS.
  The built-in `--healthcheck` selects a local target in the listener's address
  family, preserving the IPv6 listener path in the shell-free runtime image.
- `config.rs` reads the five `HATCHDOOR_SEARCH_MODEL_*` settings through
  `external_search_model_from_settings` (ADR-56, #829): URL and name together,
  an `http(s)` address with no user information, or the start is refused with
  a message naming the settings, never a value; a key or prefix without a URL
  is a warning `server.rs` logs. `ModelSetup::with_external` carries the model
  for the process's life, and `external_report` is what Settings, the startup
  and `get_model_setup_status` show (the startup status needs no token and
  names neither the model nor its server). `server.rs` logs the one line that
  says where note text goes and skips the terms and the download;
  `select_model_and_start`, `spawn_model_startup` and the retry route refuse
  while an external model is named, so nothing replaces it.
  `connect_external_search_model` asks the server for up to
  `EXTERNAL_LATER_START_CHECK` when a stored identity matches and otherwise
  reuses its dimension, or asks every `EXTERNAL_CONNECT_RETRY_EVERY` while
  `StartupTracker::set_connecting`/`set_connect_waiting` show the `connect`
  step, keeping the reason for `connect_failure`, ending on shutdown.
- `config.rs` reads `HATCHDOOR_DEMO_UMAMI_SCRIPT` and
  `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID` through `DemoAnalytics::from_settings`
  only in demo mode (ADR-55, #823): both or neither, a plain `http(s)`
  address with a host name or IPv4 address, and a UUID. Anything else is an
  error naming the setting, never its value, which `server.rs` logs once as a
  warning before it sets `AppState::demo_analytics` to `None`.
- `config.rs` also holds the test-only `log_capture::CapturedLogs`, the one
  way a test in any module captures log lines, formatted as `init_logging`
  formats them. Its `dispatch(level)` keeps a second, idle dispatcher alive
  for the whole test run, without which `tracing` can switch a log statement
  off for every thread when a thread with no subscriber reaches it first
  (#535). Tests in `server.rs`, `src/usage_report.rs`,
  `src/cache/populate.rs` and `src/cache/vault_snapshots.rs` use it.
- `StartupTracker` exposes startup/model/indexing readiness. `/ready` answers
  from it. The instance is ready when the search model is set up, the Vault
  registry loaded normally, and every active Vault's first index has settled;
  no active Vault at all satisfies the last condition, and a registry awaiting
  operator recovery never does (#453). The request trace layer in `server.rs`
  does not log a `503` from `/ready` as a failed response, since a poller
  expects it; every other 5xx is still logged at `ERROR` (#472). `report_indexing_progress` is how an Index turn reports progress,
  and it never moves a tracker that has already settled `Ready`: a routine
  reindex is one Vault's upkeep, reported on that Vault, not an instance
  readiness change (#326). Each report names its Vault and carries every
  active Vault's settled state, so while first-run indexing covers several
  Vaults, `percent` and `eta_seconds` on the startup status describe the whole
  job, weighted by tokens to embed and never decreasing within one pass; the
  `notes_*`, `chunks_*` and `tokens_*` counters stay the current Vault's. A
  queued Vault is weighted by an approximate note count the executor takes
  off-thread from directory entries alone, without its mutation guard. Model
  setup starting over starts the pass over. All of it is in memory (#373).
- `VaultRuntime` and its serialized snapshot expose only the process startup's
  local source/mode, lifecycle phase, and derived non-Git capabilities. Git
  source, mode, and capabilities are derived per Vault by
  `VaultCollectionRuntime`; the startup-status adapter is not collection
  authority and never serializes a managed-Git source or mode.
- `VaultCollectionRuntime` reconciles only newer registry snapshots into zero,
  one, or many Vault-ID-keyed `VaultControlBlock` values; an older asynchronous
  reconciliation cannot replace or re-admit work after a newer collection is
  live. `reconcile()` activates replacement control blocks (directory stat,
  retained-snapshot read, recursive watcher registration) before it takes the
  collection write lock, and holds that lock only to install the result if
  the registry revision it read is still live; otherwise it revokes the blocks
  it built and starts over (#326). During activation, it derives Ready or Stale search capability from a
  retained participating SQLite snapshot before its reconstructed Index turn
  runs; a missing, nonparticipating, or unreadable snapshot remains
  Unavailable. Each enabled block owns its
  definition and resolved Markdown root, the stored root with every symlink
  in it resolved before the retain-or-replace comparison, so the write
  layer's no-follow walk can reach it (#630); a root that cannot be resolved,
  a missing folder, keeps its stored path. A block activated Active, and a
  managed Git block the moment its checkout makes it available, first calls
  `vault::repair_interrupted_writes` with its `IntentLog`
  (`<registry folder>/write-intents/<vault-id>.json`), which finishes a
  multi-note write a dead process left recorded and sweeps the Vault's
  leftover temporary files, before the watcher starts or a write is admitted.
  It does so once per Vault per process (`repair_once`): every later
  activation, an edit or a quick disable and re-enable among them, can overlap
  a write of the retiring block that owns those files (#631, ADR-51). The
  block hands the same `IntentLog` to the mutation core through
  `intent_log()`. It also owns capability-specific activation/local
  content/search/Git/watcher status and errors, mutation and refresh locks, and
  independently cancellable watcher. Its `index_turn` (`VaultIndexTurn`:
  `running` or `waiting`, absent when idle) is the Vault's place in the
  indexing lane, published by `refresh_index_turn`, which reads the lane
  under the Vault's status lock; it is independent of `search`, which keeps
  saying what the Vault can answer while it waits (ADR-35). Status changes and
  `reconcile()` advance a
  revisioned collection snapshot and publish a `VaultCollectionRevisionEvent`
  (`collection_revision`, the affected Vault IDs, and a broad
  `VaultChangeCategory` of `definition` or `status`) over
  `subscribe_revisions()`; a subscriber that misses an intermediate advance
  still learns the current revision from the watch channel's latest value and
  should refetch broadly rather than trust `vault_ids` as a complete history.
  Disabling, replacing, or disconnecting a block first revokes operation
  acceptance, publishes its cancellation signal, and stops its watcher,
  including through already-held handles; retirement waits for both its active
  coordinator turn and any already-admitted foreground mutation to reach their
  safe boundaries. The mutation lock also carries a per-Vault count of the
  times the Vault's Markdown was rewritten under it. `acquire_mutation`
  advances it under the lock, because a foreground mutation always rewrites;
  `acquire_mutation_for_index_reads` gives a background Index turn the
  same exclusion without advancing it, and returns the generation it observed;
  `acquire_mutation_for_git_turn` gives a Git, commit or recovery turn that
  exclusion without advancing it either, and `record_markdown_rewrite` lets
  the holder advance it once its work turned out to rewrite Markdown, which
  obliges that holder to request the catch-up Index turn (#549);
  `blocking_retake_mutation_for_index` retakes the lock from a blocking thread
  and answers whether a rewrite intervened, under that one acquisition, so the
  caller decides and acts without a window in between (issue #223, following the
  `request_if_idle` rule of issue #127). The count is never readable outside a
  holder of that lock, which is the only place its value means anything.
  Unchanged Vaults retain their control blocks when another
  definition changes; disabled definitions remain visible with no capabilities
  and no active runtime. A Vault whose definition *did* change gets a
  replacement control block, and that block inherits the retiring one's
  `VaultWriteExclusion` — the mutation lock, its generation counter, and the
  refresh lock — so the exclusion's lifetime is the Vault's, not the block's,
  and an edit can never put two live mutexes on one Vault directory (issue
  #321, [ADR-25](../adr/README.md)). A Vault gets a fresh exclusion only
  when no retiring block holds its folder: a genuinely new Vault, or one
  re-enabled after its disable has passed its safe boundary, on such a
  folder. Every block an edit, a disable or a disconnect retires stays in
  `retiring` until that lifecycle's safe boundary, whatever happens to its
  Vault meanwhile. A Resume arriving before it inherits that block's exclusion,
  write ledger and undoable deletes (`recent_deletes()`, #848, which an edit of a
  running Vault carries over too), so the old Git turn and the writes after the Resume share
  one lock and one commit record (#640), and any other Vault activated on that
  block's folder, such as a new Vault added where a paused one was
  disconnected, inherits only its exclusion (#681). Whatever exclusion it
  starts from, a Vault activated on a folder equal to, inside or around the
  folders of one or more retiring blocks first waits, at each acquisition,
  until every such block's lock is free (#745); the overlap rule is the
  registry's `paths_overlap`. An edit hands the Git-lane work
  (sync, commit, recovery) its drain discarded back to the coordinator once
  the replacement block is active; a Vault left disabled or removed drops it.
  A lifecycle a newer one supersedes while it waits still starts the
  replacement blocks it installed that are still live, since the newer one
  took them as already running.
  `write_exclusion()` exposes it so a caller holding a
  guard across a reconcile can check, by pointer, that a freshly resolved
  block still serializes against what it holds.
- `ModelSetup` owns local model selection, terms acceptance, download integrity,
  and persistent setup records. Both models are pinned to a commit
  (`GEMMA_REVISION`, `NOMIC_REVISION`) and every file their loads read has a
  SHA-256 shipped in `model_setup.rs` (#643). `prepare_download` checks the
  cache through the snapshot paths the load opens, links followed, and
  removes it whole when a file differs or an unlisted regular file sits in the
  snapshot; only a cache that needs a download must find
  `MIN_SETUP_FREE_BYTES` free. A cache that was valid there is loaded without
  hashing it again; a downloaded one is checked by `verify_download` before
  its load. `point_main_at_pinned_revision` points the cache's `main` at the
  pinned commit, which is what FastEmbed's Nomic load reads; Gemma loads from
  the snapshot folder by path (`FastembedEmbedder::embedding_gemma_300m_q4_from`).
  The revision is part of each embedder identity, so a revision change
  rebuilds the vectors. Before any model file is fetched, removed or
  re-pointed (`prepare_download` on a cache that is not valid,
  `reset_download_cache`, `point_main_at_pinned_revision` moving `main`),
  `files-changed.json` is written in the model's folder; setup clears it
  once `prepare_for_embedder` has succeeded, so a start that stopped in
  between still counts as a change. Setup passes `prepare_for_embedder` a
  `ModelFiles` verdict from that record: `Fetched` while it exists,
  `AlreadyPinned` otherwise. With `AlreadyPinned`, a cache whose stored
  identity is the current one without its `-rev-` marker (written before
  #643) is kept and its identity rewritten in place; with `Fetched`, or any
  other difference, the model check wipes it (#693). `main.rs` drops
  `HF_HOME` before the runtime starts, because FastEmbed reads it ahead of
  the folder Hatchdoor passes. A
  selection or terms record that cannot be parsed reads as "terms required"
  instead of stopping the server, and records are written with `sync_all` on
  the file and its folder. It also owns the model download (#642):
  `fetch_model` fetches every file of the pinned revision that the snapshot
  lacks, through `HF_ENDPOINT`, into the model's own folder under the models
  directory, so the load needs no network. Setup runs it in a child copy of the
  executable (`fetch_command`) under `run_supervised_fetch`, which reads the
  child's `hatchdoor-model-fetch` progress lines and kills it when no data
  arrives for `DOWNLOAD_STALL_AFTER` (60 s) or the attempt passes
  `DOWNLOAD_DEADLINE` (2 h). `hf-hub` has no timeout or cancellation, and a
  stuck request holds a blob lock, so only ending the process frees both. A
  stopped download fails setup at once with `FetchFailure::status_message`
  as the startup message, skips the in-run cache reset so the next attempt
  resumes the partial files, and releases `model_setup_started` like any
  failure, so a retry needs no restart. The startup status reads `step`
  `download` during the fetch and `load` after it
  (`StartupTracker::set_model_loading`), with the phase still `Downloading`. Once the embedder is installed, startup queues
  each active Vault through the collection Index coordinator; it does not run a
  second legacy single-Vault cache build. Startup becomes Ready once every
  active collection Vault's Index turn has settled (see
  `collection_indexes_settled` below), and stays Ready through later
  rebuilds and single-Vault failures; only model setup leaves it (#326).
  `server.rs` asks `vault_executor::settle_startup` when a model finishes
  loading, because with no active Vault no Index turn follows to ask, and
  runs `settle_startup_on_collection_changes` for the life of the process. A
  selected model reads as `downloading` from process start until it has
  loaded, so nothing settles Ready without a search model (#453). On a
  restart whose Vaults all kept a searchable snapshot, that makes the
  instance Ready when the model loads rather than after the first catch-up
  Index turn. `StartupTracker::settle_ready` is the latch: it moves to Ready
  only from scanning or indexing, under the tracker's one write lock, so a
  model setup that began after the caller looked is never overwritten.
- `spawn_vault_change_watcher` reports Vault-ID-qualified change intent through
  an independently cancellable handle. A qualifying filesystem event opens a
  quiet window that later events restart, bounded by a fixed ceiling
  (`WATCH_MAX_DEBOUNCE`): a sustained write burst reports intent no later than
  that ceiling after its window opened, instead of deferring it until the burst
  stops (#229). `start_instance()`
  coalesces those intents through the shared `VaultWorkCoordinator` as Index
  requests. It is the only watcher: the transitional single-Vault adapter is
  gone with the rest of the legacy lane (#185). An event flagged `Rescan`
  (the kernel's queue overflowed and events were lost) always qualifies, since
  an Index turn is already the full rescan it asks for (#324).
- The same handle owns a folder re-scan (ADR-43, #458). Every
  `RESCAN_INTERVAL` (60 seconds, fixed, no setting) it walks the Vault, off the
  async workers, and digests each entry's path, kind, size and modification
  time, never file contents. A digest that differs from the previous round's
  sends the Vault ID on the same channel a kernel event uses, so there is no
  second route to an Index or Commit turn. It decides what counts through
  `is_vault_change_path`, the one rule `should_refresh_for_event` also uses:
  the cache database and its sidecars, `.git` and noise paths never count, a
  layer marker does. The first round only sets the baseline, an unchanged
  Vault never reports. An entry below the root that the process may not open
  costs only itself, by `vault::walk_error_costs_only_itself`, the rule the
  catalogue walk uses (#674). A round that cannot read the Vault root, or
  meets any other error under it, logs a warning, keeps the previous
  baseline and tries again next round. Cancelling
  the handle stops the re-scan with the watcher.
- The watcher is not the only producer of that intent. The mutation core
  reports every successful foreground write on the same channel through
  `VaultControlBlock::report_write`, and before that labels the Vault's
  published snapshot stale through `mark_snapshot_behind_write`, still under
  the write's mutation guard. A write is therefore indexed, committed and
  reported stale in the meantime whether or not a watcher exists or saw it
  (#324); the coordinator coalesces the two reports of one change.
- The one dispatch loop in `start_instance()` takes each turn the coordinator
  admits and runs it, and then its `publish_outcome`, on a task of its own
  through `vault_executor::VaultWorkExecutor`. It drops the turn only after
  publishing, so the next turn in that lane cannot race the outcome (see the
  Vault work execution boundary below). The loop itself holds no readiness
  policy, no turn logic, no limit of its own on concurrency, and no per-turn
  dependency assembly.
- `reconcile_and_reconstruct` activates or deactivates a scheduler-tracked
  Vault's `ManagedGitScheduler` entry (and, on deactivation, releases any held
  checkout lease) alongside its coordinator admission — `ManagedGit`, and an
  `ExistingGit` Vault in `PullOnly`/`TwoWay` mode (issue #132), both driven by
  the same `VaultSource::managed_git_poll_interval` accessor; an `ExistingGit`
  Vault in `LocalHistory` mode has no remote and is never registered.
  `set_local_content_status` (mirroring
  `set_search_status`/`set_git_status`) republishes authoritative
  local-content availability after a Git turn, since `activation_snapshot`
  only stats `vault_path` once, at `reconcile()` time, before a managed
  checkout exists. When that makes the Vault Active it also starts (or
  replaces) the Vault's watcher, which activation skipped for want of a
  directory (#324). When it makes the Vault not Active it stops that watcher
  and reports it `disabled`, and reports `search` `unavailable`; becoming
  Active again restores `search` from the retained snapshot (#641). A
  folder the operator owns (Local, and ExistingGit, whose Git turn may keep
  failing) has nothing else to re-derive this, so
  `VaultControlBlock::reprobe_local_content` stats it again through
  `stat_local_content` and publishes the result; it is a no-op for
  ManagedGit, whose Git turns create the folder.
  `VaultCollectionRuntime::reprobe_local_vault` runs it for one Vault and
  requests an Index turn if it has just become readable. `server.rs`'s
  `spawn_local_content_probe` calls it on a `LOCAL_CONTENT_PROBE_INTERVAL`
  tick (60 seconds, `RESCAN_INTERVAL`), one blocking task per Vault and
  skipping a Vault whose previous probe has not returned. The Index turn
  calls it before it scans, so a watcher or re-scan report re-probes too,
  and the management core's now-async `retry` and `refresh` call it off the
  request workers (`retry_local_content` also restarts a watcher that failed
  to start). `repair_once` holds its record locked across the repair, since
  these callers can race to activate one Vault.
  `collection_capabilities` grants `search` only to an Active Vault.
  `activation_snapshot`'s Git status defaults to `Pending`
  (an immediate first sync) for a genuinely new Vault or a
  disabled-to-enabled transition only; `reconcile()`'s non-retained-
  definition branch (an in-place edit to an already-active Vault) instead
  carries the retiring control block's actual current Git status and error
  through to the replacement (issue #97's reopening findings 1/2 follow-up)
  — otherwise every edit, not just an identity change, would force `Pending`
  and trigger an unwanted immediate real Git turn, bypassing an armed
  backoff or any other real status. A changed Git mode is the exception
  (#968, `git_status_outlives_edit`): from or to Local history, and between
  Pull-only and Two-way while failing, the replacement starts at `Pending`
  without the recovery-branch report, a queued recovery request is dropped,
  and the Vault's schedule and remembered turn are forgotten, so the new mode
  syncs (or commits) at once. `catch_up_git_status` reads the retiring block's
  status once more at install, for a turn that reported while the replacement
  was being built, and `start_replacement_block` looks at a managed Vault's
  folder once more for the same reason.
  `stat_local_content` takes the Vault's definition: for a managed Git Vault
  whose folder is missing while its checkout is on disk,
  `vault_path_unavailable` carries `VaultRuntimeErrorDetail::NotInCheckout`
  (`{"kind": "not_in_checkout"}`), which HTTP and `list_vaults` pass on. An
  error that does not say the folder is missing, such as a refused permission,
  reads `vault_path_unreadable` for a managed Git Vault.
- Disabled runtime state becomes externally nonparticipating immediately;
  reconciliation retires the corresponding disposable snapshot after admitted
  work reaches its safe boundary and before its mutation response completes:
  disable removes participation and disconnect deletes only that Vault's rows.
  A short reconciliation phase lock makes state application and immediate
  coordinator drain/activation decisions atomic across competing revisions,
  but is released before any safe-boundary wait. A retirement failure is
  returned through the mutation boundary rather than reported as ordinary
  lifecycle success.
  A current-revision retry or restart converges disabled participation and
  removes cached Vault IDs absent from the registry; an older revision fences
  itself before those cache side effects.

**Consumed dependencies:** nearly every backend boundary. This is expected for
a composition boundary and is not a reason to introduce per-domain service
traits. Collection activation consumes redacted registry definitions and their
store-resolved local Markdown roots and does not read credentials. Git-turn
dispatch, which does read them, moved out of this boundary into the Vault work
execution boundary below (#197).

**Coordination rule:** any work packet touching these files must name the
specific field, route, startup phase, or integration being changed. Adding an
`AppState` field requires identifying every constructing test fixture.

**Invariants:**

- One binary serves HTTP, MCP, and the SPA over one shared core (ADR-02).
- Unsafe public/auth and demo configurations fail at startup (ADR-07).
- Model inference remains local and CPU-capable (ADR-04).
- Cache refresh preserves the disposable-read-model contract (ADR-01/06).
- The runtime image cannot assume a shell (ADR-12).

**Validation:** `cargo test server`, `cargo test test_instance`, `cargo test app_state`,
`cargo test config`, `cargo test startup`, `cargo test model_setup`,
`cargo test vault_runtime`, `cargo test vault_executor`,
`cargo test vault_watcher`, followed by the full backend checks.

### Background work coordination

**Kind:** infrastructure/runtime scheduling.

**Owned paths:** `src/vault_work.rs`.

**Public contract:** `VaultWorkCoordinator` is the cloneable request side and
`VaultWorkWorker` is the unique admission side of one instance-wide in-memory
queue with two lanes (ADR-31). Index and Repair turns share the indexing lane,
one turn at a time across every Vault. An Index turn may pause part-way for
another Vault and rejoin that lane (ADR-35): `another_vault_waits_to_index`
is the question it asks, and `requeue_paused_index_turn` moves its Vault's
one indexing position to the back, folding in any rerun requested while it
ran, and refuses a drained Vault so lifecycle still discards paused work.
`vault_is_stopping` answers whether a Vault is drained or the queue is shut
down, so a running Index turn stops at its next chunk instead of embedding
to the end while Pause, an edit, disconnect or SIGTERM waits for it (#640).
`drain_vault` returns the kinds it discarded, and
`wait_for_vault_safe_boundary` also returns once a newer lifecycle has
reopened the Vault, so a Pause superseded by a Resume does not wait for the
resumed Vault's work.
`index_lane_state` (`IndexLaneState::Running` or `Waiting`) says where a
Vault's indexing stands, and the one observer set with `observe_index_lane`
is called, outside the queue lock, with each Vault whose indexing may have
moved; it re-reads the state rather than being told it, so racing
notifications cannot publish an older answer. Setting it reports every Vault
already queued, since startup reconstruction queues first Index turns before
the executor sets it. Git, Commit and Recovery turns
share the
Git lane: they never wait for an Index turn or for another Vault's Git work, at
most four Vaults (`GIT_LANE_WIDTH`, a constant, not a setting) run Git work at
once, and one Vault runs one Git-lane turn at a time. A Vault beyond the cap
waits for a slot, never for indexing. `VaultWorkWorker::next_turn` returns a
`VaultWorkTurn` that holds its lane slot until it is dropped, so the dispatch
loop runs each turn on its own task and the lanes, not the loop, bound the
overlap; the `#[cfg(test)]` `run_next` takes, runs and drops one turn for tests
that drive turns one at a time. Both lanes share one FIFO of request
positions, so a caller taking one turn at a time sees plain request order.
`VaultWorkKind`, `VaultWorkRequest`, `ScheduleResult`, `VaultWorkOutcome`,
and `VaultWorkError` expose deterministic one-operation turns, request
coalescing, lifecycle rejection, and Vault-qualified returned outcomes. Index
work includes local embedding work; Git, commit, and repair remain distinct
operation kinds. `VaultWorkKind::Commit` is separate from `Git` rather than a
flavour of it (#267) precisely so the two coalesce independently: a purely
local commit costs nothing and can run on every change, while talking to a
remote costs a round trip and stays on the Vault's schedule, and folding them
together would let a due sync swallow a pending commit or the reverse.
`VaultWorkKind::Recovery` (ADR-30) is its own kind for the same reason: an
operator's request to publish a conflicted Vault's recovery branch must
neither swallow nor be swallowed by a sync due at the same moment.
`VaultWorkError::after_completing_the_rest` marks a failure that did all its
work except for the files it names; `completed_the_rest` reads the mark (#890).
A stopped worker returns `None` rather than waiting for discarded work.
`VaultWorkCoordinator::request_if_idle` is `request` for an automatic,
unattended producer: it admits a turn only when that kind is neither active
nor already pending for the Vault, and never adds the one guaranteed rerun
`request` gives an already-active turn. The check and the enqueue happen
under the one lock that owns the answer, so no second, separately tracked
notion of "is this Vault busy" exists to drift out of agreement with it
(issue #127, replacing the read-then-act `has_work` bridge added for #97's
reopening finding 1). `has_work` remains only as a `#[cfg(test)]`
observation. A user-driven request — a manual sync or retry — still uses
`request` and its guaranteed rerun. `request_rerun_if_admitted` is the
mirror, decided under the same lock: it adds the rerun only while that kind is
already active or pending for the Vault, and never starts a turn on an idle
one. Its one production caller is the Vault work executor's
`sync_rewrote_markdown`, for a failed sync that may have rewritten notes
under an Index turn (#549).

**Consumed dependencies:** durable `VaultId` identity and Tokio notification.
The queue owns no Markdown, SQLite, Git, or lifecycle state.

**Consumers:** collection runtime reconstructs and drains work for lifecycle
transitions; its `drain_vault` and boundary waits cover both lanes without
knowing they exist. `handlers/vaults.rs` reaches the coordinator only indirectly,
through `VaultCollectionRuntime::reconcile_and_reconstruct` after a registry
mutation, and directly through `ManagedGitScheduler::sync_now`/`retry_now` for
manual Git control and `VaultWorkCoordinator::request` for the one-Vault HTTP
refresh control — it never calls `drain_vault` itself. Runtime
composition (`src/server.rs`) runs every admitted turn on its own task through
`vault_executor` and joins them all before it exits; Repair remains separately
owned. `git::ManagedGitScheduler`'s
`tick` is the one production caller of `request_if_idle`. `vault_executor`
is the one caller of `requeue_paused_index_turn`,
`another_vault_waits_to_index` and `vault_is_stopping`, and sets the
index-lane observer.

**Coordination paths:** `src/lib.rs` for the module export; runtime composition,
per-Vault watcher intent, cache refresh, Git lifecycle, and repair producers
when their owning packets integrate the coordinator.

**Invariants:** one Vault occupies at most one FIFO position per lane; one
operation runs per turn; at most one Index or Repair turn runs at once; at most
four Vaults run Git-lane turns at once, and never two for the same Vault;
Index and Repair turns run in FIFO order, and a paused Index turn goes
behind everything already queued, never ahead; duplicate pending work
coalesces per
lane and duplicate active work retains at
most one rerun, except through `request_if_idle`, which an automatic producer
uses to add none; remaining work returns to the tail; a returned failure completes
its turn and remains attributable to one Vault. So does a panic in a turn's
future, in either lane: `VaultWorkTurn::run` catches it and completes the turn
with a non-retryable `TURN_PANICKED` (`vault_work_turn_panicked`) failure, so
one panicking turn cannot end the dispatch loop or leave its Vault's safe
boundary unreachable (#326). A turn completes only when it is dropped, which
also covers a turn abandoned midway; the dispatch loop drops it after
publishing its outcome, so the next turn in that lane never races that
publication, as in the single serial loop before ADR-31.
The queue adds no same-Vault gate between the lanes: the Vault's mutation lock
is the guard (ADR-25, ADR-31 decision 4), and no turn takes two Vaults' locks.
The queue stays disposable and adds no priorities, persistence, third lane,
configurable cap, generic timeout, or forced cancellation. Runtime lifecycle
stops new work, discards queued work in both lanes, and waits for the safe
boundary of whatever the Vault has running in either; restart reconstruction
uses durable definitions and current local-content/Git status.

**Validation:** `cargo test vault_work`, the runtime-composition tests when a
consumer is integrated, and the full backend checks.

### Vault work execution

**Kind:** infrastructure/runtime execution.

**Owned paths:** `src/vault_executor.rs`, `src/vault_executor/tests.rs`.

**Public contract:** `VaultWorkExecutor` is where one admitted turn runs.
`run` executes exactly one `VaultWorkRequest`; `publish_outcome` applies what
the collection concludes from a finished turn. The executor is assembled once
at startup and binds one immutable `ConfigSnapshot` at the start of every
turn, so an admitted operation observes a single configuration view while a
saved setting still reaches the next turn without a restart — that is where
`git::config::author_defaults` (the instance-wide `HATCHDOOR_GIT_AUTHOR_NAME`/`_EMAIL`
commit identity, overridden per Vault by
`git::config::resolve_commit_identity`) and `HATCHDOOR_EMBED_LAYERS` are read.
`recover_corrupt_cache`, started once by `server.rs` and stopped on shutdown,
waits for the cache's corruption signal. It runs handle replacement and
quarantine on the blocking pool, then requests an Index turn for every active
Vault through the existing coordinator. It reports `cache_rebuilding` on each
Vault until its turn starts, or `cache_recovery_failed` while retrying a failed
recovery. It creates no new indexing lane and changes no Markdown.
`settle_startup` latches startup Ready, and is the one place that does:
`publish_outcome` asks it after an Index turn, and runtime composition asks
it when model setup finishes and, through
`settle_startup_on_collection_changes`, whenever the collection changes. It
refuses while model setup is pending (terms outstanding, a download in
flight, a failed setup) and, when no Vault is active, while the Vault
registry needs operator recovery or cannot be read (#453). The registry is
read only in that case: active Vaults came from a registry that loaded. `collection_indexes_settled` is the Vault half of that rule:
every active Vault's Index turn has settled — searchable (`Ready` or
`Stale`), failed with the failure on that Vault's own status, or with no
local Markdown to index. A collection with no active Vault is settled, so an
instance with no Vaults, or with every Vault disabled, is ready once its
model is set up (#453). A single
Vault's failure never marks the instance failed (#326). The same settled
rule, as `indexing_participants`, goes to the startup tracker with every
first-run Index progress report and again after each finished turn, so the
startup reading covers the whole collection; the first report of a pass also
spawns one thread that counts the queued Vaults' `.md` files from directory
entries, under the Vault's exclusions and without its mutation guard (#373).
`publish_outcome` also retries a retryable Index failure (other than `embedder_not_ready`)
through `request_if_idle` after a backoff that starts at
`INDEX_RETRY_BASE_DELAY` and doubles, at most `INDEX_RETRY_LIMIT` times per
run of consecutive failures; a success resets the count. While the embedder
`waits_for_server` (an external search model whose server cannot be reached,
ADR-56) the limit is lifted and the backoff stays at its longest, 16 times the
base. A turn that
panicked (`TURN_PANICKED`) gets its Vault's failed search status published
here, since the turn never reached its own publication. `publish_outcome` logs the outcome first and contains a panic in its own work, because it runs on the shared dispatch loop outside the turn's panic boundary; the Vault control block's status lock tolerates poisoning so a turn that panicked while holding it cannot make every later read or publication of that Vault panic. Per ADR-13/ADR-18 this is a plain module with a
small public surface — no trait and no framework. Which turns overlap is the
coordinator's decision (ADR-31): `publish_outcome` runs on each turn's own
task, so the Index retry backoff and the commit cooldown behave the same
whichever lane the turn ran in.

- `dispatch_vault_index_turn` executes a `VaultWorkKind::Index` turn for one
  active Vault. It first re-probes a Local Vault's folder
  (`reprobe_local_content`, on the blocking pool) and returns `Ok` without
  scanning for any Vault whose activation is not `Active` (#641): every
  producer, model setup and collection reindex included, goes through this
  one gate, and the probe or Git turn that makes the Vault readable requests
  its turn. Through `dispatch_vault_index_turn_with_progress`, `run`
  hands it an `IndexTurnSlicing` (the coordinator and `INDEX_TURN_SLICE`,
  five minutes of embedding, a constant per ADR-14; tests shorten the
  executor's `index_slice`). Once the build has embedded for a slice, it asks
  before each further chunk whether another Vault is waiting to index, and
  if one is, the build stops (`cache::IndexYield`,
  `SnapshotPublication::Paused`). The turn then requeues its Vault behind
  every Vault already waiting, publishes the search status its retained
  generation supports with no error (`retained_search_status`, shared with
  the failure path), and returns `Ok`: a pause is not a failure, and the
  next turn resumes from the saved progress. A turn that has embedded
  nothing yet, or has nothing left to embed, never pauses for another Vault.
  Whatever it has embedded, it stops before its next chunk once its Vault is
  drained or the coordinator shuts down, and is not requeued: the lifecycle
  that drained it, or the next start, requests a fresh turn that resumes from
  the saved progress (#640). It acquires that
  Vault's foreground mutation and refresh
  boundaries, builds an authoritative Markdown index and isolated candidate
  cache off the async runtime, hands that scan's asset catalog and layer map
  to the control block for the demo asset check (#377), publishes a structure-only participating
  snapshot before vector embedding on a first build so browsing does not wait
  for semantic search, atomically publishes only that Vault's complete shared
  snapshot, and publishes Ready, Stale, or Unavailable search state without
  changing another Vault's snapshot or status. A retained snapshot is marked
  stale for the duration of the rebuild, not only after a failure.
  The status the turn publishes as it starts follows that retained
  generation (`opening_search_status`, #483): `Stale`, which keeps the search
  capability, when the generation is participating and searchable, and
  `Indexing` otherwise, a vectorless generation included. It is published
  after the stale mark, so the status never leaves `Ready` while the snapshot
  still reads fresh, unless the mark itself failed, which is logged. A clean
  rebuild of a searchable Vault likewise reports `Ready` just before its
  fresh row is published, under the retaken mutation guard, and a turn whose
  structure pass wiped that generation (a changed search model) without
  replacing it drops back to `Indexing`.
  The foreground mutation guard spans the read phase only — the authoritative
  scan, the structure pass, and every per-note content read — so a turn can
  never observe half of a multi-file foreground mutation, and is released at
  the read/embed boundary inside the candidate build. Holding it across the
  embedding pass parked every HTTP and MCP Markdown write behind a turn that
  was no longer reading anything, long enough for the caller's transport to
  give up on a write that had already landed (issue #223). The turn retakes
  the guard to publish and, when a foreground mutation or a sync that
  reported `ManagedGitOutcome::Pulled` completed while it was
  released, publishes that generation `VaultSnapshotFreshness::Stale` rather
  than `Fresh` and settles the runtime at `VaultSearchStatus::Stale` rather than
  `Ready` — the same pair `retained_snapshot_search_status` derives from that
  row after a restart. It still participates, still holds the search
  capability, and still answers search; the catch-up turn that makes it
  `Ready` is armed by the watcher's change intent for a write and by
  `publish_managed_git_turn_outcome` for a sync, which requests one after
  every success while the Vault is active and its files are readable. A
  commit turn, a recovery turn, and a sync that found nothing or only
  committed and pushed hold the guard without advancing the generation, so
  they never make an Index turn publish stale: a stale verdict with no turn
  behind it stood until something unrelated reindexed the Vault (#549). A
  failed sync cannot say whether a merge landed before it failed, so
  `sync_rewrote_markdown` advances the generation for it only while an Index
  turn is admitted, and requests the catch-up Index turn itself under the
  guard (`VaultWorkCoordinator::request_rerun_if_admitted`); with none admitted it advances nothing and queues nothing, so a
  failing remote does not reindex the Vault on every retry. Retaking the guard happens
  while the cache's process-wide model epoch is held, so that acquisition is
  the one place the epoch waits on a per-Vault lock; the wait is bounded by one
  in-flight foreground mutation, and no mutation path takes the epoch, so the
  order cannot cycle. A turn
  requested before first-run model setup has installed the embedder defers
  with `embedder_not_ready` rather than wiping a valid cache.
- `dispatch_git_turn` executes a `VaultWorkKind::Git` turn. One shared
  shell owns everything the three Git-capable source kinds have in common —
  the per-Vault commit identity, the credential read, the mutation-lock hold,
  `spawn_blocking`, panic mapping, and outcome publication — and
  `plan_git_turn` supplies only what differs (issue #128). A `GitTurnPlan`
  names three variations: whether the turn holds
  `VaultControlBlock::acquire_mutation_for_git_turn`, the error code a panic is reported
  as, and its `GitTurnWork` — `Leased` (the managed checkout, which cannot be
  built or run without that Vault's lease) or `Unleased` (an operator-owned
  checkout, which never takes one).
  - `ManagedGit`: obtains that Vault's checkout lease from
    `ManagedGitScheduler` (reused across turns for as long as the Vault stays
    active in this process — issue #95), then the mutation lock, runs
    `git::run_managed_git_turn`, and hands the lease back afterward. The lease
    is always acquired before the mutation lock, and nothing else in the
    codebase acquires it, so the two can never be taken in opposite orders.
  - `ExistingGit` in `PullOnly`/`TwoWay`: runs
    `git::run_existing_git_remote_turn` against the checkout that already
    exists at the Vault's `repository_path` — no checkout lease, see the Git
    synchronization boundary below for why `ManagedCheckoutLease` does not
    apply to an already-existing, operator-owned checkout — but under the same
    `acquire_mutation_for_git_turn` hold as the managed-Git path, so a foreground Markdown
    write can never race either kind of turn's working-tree phases.
  - `ExistingGit` in `LocalHistory`: delegates to `plan_commit_turn`, because
    for a Vault with no remote the Git turn always was a commit and nothing
    else. Since #267 nothing production requests `VaultWorkKind::Git` for such
    a Vault, because activation, the watcher and manual control all ask for
    `Commit`, so this arm is a defensive alias rather than a live path.
  - `Local`: no Git turn at all; returns without publishing anything.

  Every branch that can commit is handed the Vault's `write_ledger()` so the
  commit it makes is named by the writes it records (#249).

  Both locked paths hold the mutation lock for the whole blocking turn
  (coarser than the legacy single-Vault task's fine-grained per-phase locking
  that released across network-only fetch/push) rather than only across
  working-tree-mutating phases; splitting `synchronize_managed_checkout` into
  independently lockable phases to match that finer discipline was judged a
  materially larger change than issue #96's reopening warranted.
- `dispatch_commit_turn` executes a `VaultWorkKind::Commit` turn: the local
  half of Git, on its own (#267). `plan_commit_turn` resolves the Vault's
  source and mode to `git::run_local_history_git_turn` (Local history, no
  mutation lock, given the source's registered `repository_path`, #678),
  `git::run_existing_git_commit_turn` (`ExistingGit` Two-way, mutation lock held because `prepare_two_way_worktree` stages from the whole
  checkout's status), or `git::run_managed_git_commit_turn` (`ManagedGit`
  Two-way, lease *and* mutation lock). Pull-only and `Local` plan nothing and
  return `Ok(())`: the first refuses writes and must leave its operator's own
  drift alone, the second has no Git. The turn itself runs through
  `run_planned_turn`, the same lease/mutation-lock/`spawn_blocking` shell a
  Git turn uses, extracted so neither kind has its own copy.
- `finish_commit_turn` publishes a commit turn's outcome, and is deliberately
  not `finish_git_turn` on three counts. It does not feed
  `ManagedGitScheduler`, because a commit is not a check of the remote and
  must not move the schedule that governs one. It does not request an Index
  turn, because the watcher change that asked for this commit already
  requested one, which is also what keeps a Vault whose Git is broken
  indexing normally. And a failure arms that Vault's `git::CommitCooldown`,
  so a standing failure costs one turn per cooldown window rather than one per
  save; a success clears it. Status publication is otherwise identical to a
  sync turn's: `Ready`, or `Unavailable` with the structured error and its
  affected paths. A commit that succeeds clears only a failure a commit could
  have caused: a standing remote-only failure (`git::managed_task::is_remote_only_failure`:
  a conflict with the remote, a refused push, an exhausted push race, an
  unreachable remote, rejected credentials, unpushed Pull-only commits) stays
  published, file list included, until a sync turn resolves it (#323). Syncs
  run on the poll interval and commits on every save, so the earlier rule,
  a commit clears everything, erased a conflict within one save of it
  appearing. A commit turn that only left files out
  (`VaultWorkError::completed_the_rest`) committed the rest, so its report
  does not replace a standing remote-only failure either, and a file left out
  for its size is not one itself. A sync turn that only left files out clears the recovery
  branch report as a successful one does (#890).
- `dispatch_recovery_turn` executes a `VaultWorkKind::Recovery` turn
  (ADR-30): it re-checks the Vault's `publish_recovery` capability (a sync may
  have resolved the conflict while the request waited), then
  `plan_recovery_turn` resolves a Two-way source to
  `git::run_existing_git_recovery_turn` or `git::run_managed_recovery_turn`
  (lease for the managed one), both under the mutation lock and through the
  same `run_planned_turn` shell, which is generic over the turn's output for
  this reason. `finish_recovery_turn` publishes only the Vault's
  `recovery_branch` status, keeping an earlier publication's fields on a
  refusal for the same branch: it never touches Git status, never feeds
  `ManagedGitScheduler`, and never requests an Index turn, because a publish
  is not a check of the remote and the conflict stays the Vault's failure.
  `publish_managed_git_turn_outcome` clears `recovery_branch` on a successful
  sync.
- `publish_managed_git_turn_outcome` is the single publication path every Git
  turn exit reaches: Git status always, plus authoritative local-content
  availability on success (`activation_snapshot` only stats `vault_path` once,
  at `reconcile()` time, before a managed checkout exists). `finish_git_turn`
  then calls `ManagedGitScheduler::record_outcome`, so the next attempt is
  armed, but only for an outcome a Vault was told (#968). A Vault
  that already has a usable checkout stays browsable through a later sync
  failure. A failed managed turn changes local-content status in two cases
  (#898): its folder is gone, which makes the Vault unavailable, or an
  unavailable Vault's folder is back inside its own checkout, which serves it
  again and requests its Index turn. One that stays unavailable has its
  `activation_error` published again, since the turn may have changed whether
  the checkout is on disk (#968). `report_turn` reports a finished turn of any
  kind to the Vault's live control block, also when an edit replaced the block
  the turn started with, and again when one replaces it during the report. An
  edit that changed the source or the Git mode leaves nobody to tell. A sync
  dropped that way, and any turn an edit overtook before it had the mutation
  lock, runs again for the edited Vault (`run_again_for_edited_vault`, through
  the runtime's `request_or_keep`). A successful
  turn with usable local Markdown requests that Vault's Index turn through the
  same coordinator.

**Consumed dependencies:** the work coordinator, the collection runtime and its
per-Vault control blocks, the Vault registry, the managed-Git scheduler and
turn functions, the disposable SQLite cache, the embedder, live configuration,
and the startup tracker — every one of them a field of `AppState`, which
`from_state` reads them off, so the composition root assembles nothing.
Managed-Git dispatch is the one place outside the registry that reads
plaintext credentials, through the crate-private `https_credentials`
accessor, for Git authentication only.

`report_index_lane_on_vault_status`, called from `from_state`, sets the
coordinator's index-lane observer so every change to a Vault's place in the
indexing lane reaches its `index_turn` status, whichever producer queued the
work (ADR-35 decision 5).

**Consumers:** `src/server.rs`'s dispatch loop, which runs each admitted turn
and its `publish_outcome` on a task of its own. Nothing else constructs a
`VaultWorkExecutor`; lifecycle tests in `src/vault_runtime/tests.rs` reach the
`#[cfg(test)]` `dispatch_vault_index_turn` seam directly.

**Coordination paths:** `src/lib.rs` exports the module; `src/server.rs` owns
the loop that calls it.

**Invariants:** one turn observes one settings snapshot; every Git turn exit
publishes through one path; the mutation lock is never acquired before the
checkout lease; an Index turn holds the foreground mutation guard across every
read it makes of the Vault and publishes a generation built across a foreground
mutation as stale; a returned failure is the turn's result, not a panic; no turn
starts its own scheduler or decides which other turns may overlap it.

**Validation:** `cargo test vault_executor`, `cargo test vault_work`,
`cargo test vault_runtime`, `cargo test managed_task`, followed by the full
backend checks.

### Live configuration foundation

**Kind:** infrastructure/runtime state.

**Owned paths:** `src/runtime_config.rs`, `src/settings_place.rs` (which file holds the
settings, taking over the one 2.x kept in the cache folder, #1050, and reading its MCP token
for the carried-over key, #1051).

**Public contract:** `RuntimeConfig`, `ConfigSnapshot`, `ResolvedSetting`,
`SettingSource`, `Environment`, `SETTINGS_SCHEMA`, `live_settings_defaults`,
`RETIRED_SETTINGS`,
`SettingsPlace` (`mcp_token_of_2x`, asked by runtime composition at the first start after 2.x), `StartingSettings`, `is_truthy`, `RuntimeConfig::stored_in`, and the versioned
`settings.json` file format. `RuntimeConfig::snapshot` gives one immutable,
lock-free configuration view to bind at the start of an operation;
`RuntimeConfig::save` serializes writes, persists first, then publishes the
new view. `RuntimeConfig::remove_stored` lets the registry's startup step
purge the retired keys, persisting before publishing and leaving
environment pins and unrelated values untouched. `RETIRED_SETTINGS` names
them (`HATCHDOOR_EXCLUDE` and the Git-lane keys, not the two author keys):
still listed by the defaults so the settings document keeps its shape, but
refused by the settings save and purged at every start (#644).
`RuntimeConfig::validate_and_save` runs a caller-supplied decision
against the snapshot current at the moment the write lock is taken and only
persists on success, so validation and persistence serialize behind the same
lock (no separate read-then-write race). `ConfigSnapshot::required` is the one
accessor for "this key's value, or a descriptive error" that `src/config.rs`,
`src/mcp/config.rs`, `src/git/config.rs` and `src/arrival.rs` (which also owns
the names of its two keys) all call rather than each keeping
its own copy; `ConfigSnapshot::pinned_count` and `RuntimeConfig::settings_path`
support the startup pinned-setting log line and local-versioning `.gitignore`
setup respectively.

**Consumers:** runtime composition constructs the startup instance. The
settings HTTP API and the archive, index, MCP, and git live consumers bind a
snapshot in their respective capability boundaries. People and access compares the
startup snapshot with the one before (#1044). `src/settings_place.rs` reads
`InstanceStateStore`, `people::saved_copies` and the registry step's
`holds_an_unconverted_install` to tell an update from 2.x. The legacy single-Vault
import reads one startup snapshot and removes migrated stored keys only after
the Vault registry commit succeeds.

**Coordination paths:** `src/lib.rs` exports the boundary. Runtime composition,
`src/config.rs`, `src/mcp/config.rs`, `src/git/config.rs`, and `src/app_state.rs`
consume it as live settings are integrated; no consumer may re-read process
environment variables after startup.

**Invariants:** environment values that are non-empty after trimming are
captured once and remain pinned above stored values. The store lives in the state
folder unless the deployment-only override selects another path. The one 2.x kept
beside the cache database is read once, never written, and `instance.json` section
`settings` says that this happened (#1050). It is
created with `0600` permissions on Unix. Corrupt, unsupported, and future
schemas fail with recovery guidance and are never overwritten.

**Validation:** `cargo test runtime_config`, `cargo test settings_place` and
`cargo test update_from_2x`, followed by the full backend
checks.

### Instance settings

**Kind:** domain/orchestration.

**Owned paths:**

- `src/settings.rs`
- `src/settings/tests.rs`

**Public contract:** `listed`, every setting as the web app shows it; `save`, which checks,
stores and applies a `PatchSettingsRequest` for a `VaultAccess` and answers
`SettingsResponse` or a `SettingsRefusal`, with how the request would arrive under the
settings it asks for; `for_the_security_page`, the settings that page shows; `for_a_key`, the settings an admin key may
change, as `SettingResponse`; `MAX_IN_MEMORY_UPLOAD_BYTES`.

**Status:** Moved out of `src/handlers/settings.rs` by #1043, when MCP became a second door
(ADR-19). The wire shape did not change, and the HTTP adapters section describes it.

**Consumers:** `src/handlers/settings.rs`, `src/handlers/security.rs` and
`src/mcp/tools/managing.rs` (`get_settings`, `change_settings`).

**Consumed dependencies:** Live configuration, `AppState`, `VaultAccess` and `PeopleAccess`
(`prove_admin`, `settings_changed`), `arrival::Arrival` and `door::lets_in` (whether a change
would refuse the request that asks for it), Usage report, Update check and Model setup's report.

**Coordination paths:** `src/lib.rs` (module export), `src/runtime_config.rs` (the schema).

**Invariants:** an agent changes only what `A_KEY_CHANGES` names, so a new setting is out of
its reach until it is added there, and one it may not change stops the whole save. The two
agent switches, the second-step rule, the trusted proxy and "HTTPS only" ask a person for the proof.
A proxy or "HTTPS only" that would refuse the very request that saves it is not saved, and
"HTTPS only" is turned on over HTTPS alone (#1046). The activity record gets the names of what
changed and never a value.

**Validation:** `cargo test settings`, followed by the full backend checks.

### Filesystem rename-flag capability

**Kind:** infrastructure/filesystem foundation.

**Owned paths:** `src/rename_flags.rs`.

**Public contract:** `RenameFlag`, `FlagSupport`, `support`,
`flag_unavailable`, `rename_flagged_at`, `rename_flagged_paths`, and the
test-only `force_unsupported_for_tests` and
`force_misreported_folder_exchange_for_tests`.
`support` answers whether one `renameat2` flag works on the filesystem holding
a directory, by performing the real operation on dot-prefixed scratch names
there and caching the verdict per filesystem. `flag_unavailable` is the
question a failed flagged rename asks: it combines the errno with that probe,
so misuse of the syscall stays an error while a filesystem that does not
implement the flag earns a fallback. `RenameFlag::ExchangeWithFolder` is
`RENAME_EXCHANGE` between a file and a folder, supported only where the folder
listing is right afterwards. FAT performs that swap and then lists it wrongly
without an error, so a caller asks `support` before swapping and swaps only on
`Supported`, never on `Undetermined` (#911).

**Consumed dependencies:** `libc` and the local filesystem only. Nothing here
knows about Vaults, notes, or Git.

**Consumers:** the Vault mutation write layer (`src/vault/write/fs_ops.rs`) for
its conditional-write and move commits, the Vault-qualified mutation core
(`src/vault_mutation.rs`) for the reported write capability, Vault runtime
activation (`src/vault_runtime.rs`) for the one-line-per-Vault report, the
managed Git checkout install (`src/git/managed_checkout.rs`), and the move of a
whole folder (`src/folder_move.rs`).

**Coordination paths:** `src/lib.rs` exports the boundary.

**Invariants:**

- The verdict comes from performing the operation, never from a filesystem's
  name or version (ADR-26).
- `Undetermined` is a distinct answer from `Unsupported`, and a directory the
  probe cannot use reports the former: a Vault unwritable for its own reasons
  is never reported as lacking compare-and-swap. Only a definite verdict is
  cached, so a directory that later becomes usable is re-probed, and because
  the cache is keyed per filesystem, a read-only directory on a filesystem
  already known to be capable answers `Supported`.
- A probe leaves nothing behind: its scratch names are dot-prefixed, which the
  Vault already excludes as noise, and it unlinks them on every path.
- A bare `EINVAL` is never on its own proof that a flag is missing, because it
  is equally the errno for misusing the call.

**Validation:** `cargo test rename_flags`, plus `cargo test vault::write` and
`cargo test vault_mutation` for the callers, followed by the full backend
checks.

### Vault collection registry

**Kind:** infrastructure/persistent domain state.

**Owned paths:**

- `src/vault_registry.rs`
- `src/vault_registry/adding.rs`
- `src/vault_registry/moving.rs`
- `src/vault_registry/removed.rs`
- `src/vault_registry/tests.rs`
- `src/vault_registry/unfinished.rs`
- `src/vault_migration.rs` (the registry's startup step)

**Public contract:** `DEFAULT_VAULT_REGISTRY_PATH`, the startup step
`vault_migration::{prepare_registry, RegistryStartupError,
LEGACY_MIGRATION_DOC_URL, stored_retired_settings_warning}`,
`REGISTRY_SCHEMA_VERSION`, canonical `VaultId` generation and parsing,
`VaultRegistryStore`, immutable `VaultRegistrySnapshot` values, explicit
`VaultRegistryState::Ready` versus `Recovery`, structured recovery/error
types, redacted `VaultDefinition` projections, tagged `VaultSource` values for
local, existing-Git, and managed-Git Vaults, `VaultGitMode`, credential write
inputs/updates, validated `add`/`edit`/`enable`/`disable`/`disconnect`
operations, `edit_prepared` with its `PendingEdit` and
`PreparedEditError` (#639), (a configured Git branch must pass `git2::Branch::name_is_valid`,
#638), store-owned `vault_path` resolution for runtime consumers, the
crate-private `ensure_outside_instance_state` containment check the folder
listing reuses to hide instance state, the crate-private
`vault_migration::holds_an_unconverted_install`, which `src/settings_place.rs` and
runtime composition ask before anything is written (#1050), the crate-private
`canonical_or_normalized` path resolution the management core's agent mount
rule reuses (#700),
a remote-backed source's own `poll_interval_secs` (issue #97's reopening
finding 2: per-Vault, not scheduler-wide; `#[serde(default)]`s to 24h so a
registry record written before this field existed keeps loading under the
same `REGISTRY_SCHEMA_VERSION`, and `add`/`edit` reject a value below 60s,
mirroring `git::managed_task::BACKOFF_MAX`). Issue #132 gives `ExistingGit`
the same field (also `#[serde(default)]`, also floor-checked in
`PullOnly`/`TwoWay` — unchecked and unused in `LocalHistory`, which has no
remote), alongside `ManagedGit`'s. `VaultSource::git_mode` (`None` for a local
folder) and the crate-private `same_source_identity` answer whether an edit
changed what a Vault's Git status is about, for the collection runtime, the
work executor and Vault management (#968). `VaultSource::managed_git_poll_interval`,
the read accessor `ManagedGitScheduler`/`handlers/vaults.rs` use to consume it,
the crate-private `is_safe_https_repository_url` validator shared with the
managed-checkout boundary, the crate-private `https_credentials` accessor
that returns plaintext credentials for one Vault ID (`None` for both an
absent Vault and one with none configured, so it cannot be used to probe
existence) for the managed-Git Git-turn dispatch boundary's internal use only
— never exposed to HTTP, MCP, or any other external-facing surface,
explicit empty initialization (`initialize_empty`), and the
versioned `/data/state/vaults.json` format. An absent file
is a complete revision-0 zero-Vault state and is not created by reads; only a
definite `NotFound` counts as absent, and any other read or stat failure is a
`Storage` error rather than an empty registry a mutation could commit over
(#325). `add`, `edit`, and `enable` refuse, as `InvalidSource`, a `Local` root
or `ExistingGit` checkout that contains or sits inside the registry's own state
directory or any directory named through `with_reserved_directories` (runtime
composition passes the cache and settings directories); a `ManagedGit`
checkout, whose location under the state directory the store itself chooses,
is exempt (#325). Commits
are serialized by normalized registry path across all store handles in the
process, compare the expected persisted revision, increment it once, and
atomically replace the file with owner-only permissions. Corrupt, unsupported,
future-schema, or structurally invalid definition files expose no Vault records
and are never overwritten automatically.

Issue #130 gives `VaultRecord`/`VaultDefinition` two further optional fields,
both `#[serde(default)]` so a registry written before they existed keeps
loading under the same `REGISTRY_SCHEMA_VERSION` (the `poll_interval_secs`
precedent above): an `archive_folder`, normalized to a single-trailing-slash
form (e.g. `"Archive/"`) and read by `VaultDefinition::archive_folder`, and a
`commit_identity` (`VaultCommitIdentity { name, email }`, not a secret —
unlike credentials it round-trips through every projection unredacted) read
by `VaultDefinition::commit_identity`. Both are absent by default; the
instance-wide `HATCHDOOR_ARCHIVE_PREFIX` setting and
`HATCHDOOR_GIT_AUTHOR_NAME`/`HATCHDOOR_GIT_AUTHOR_EMAIL` settings apply when
absent. The same issue makes `HttpsCredentials`' input username optional:
`normalize_credentials` substitutes the documented
`HTTPS_CREDENTIALS_USERNAME_PLACEHOLDER` constant when a caller supplies a
token alone, and validation now rejects only an empty token, not an empty
username.

`vault_migration::prepare_registry` is the registry's startup step, all that
remains of the legacy single-Vault import #427 removed (ADR-40). A start that
finds a registry purges every retired setting from stored settings
(`runtime_config::RETIRED_SETTINGS`: `HATCHDOOR_EXCLUDE`,
`HATCHDOOR_GIT_SYNC_ENABLED`, `_HTTPS_TOKEN`, `_HTTPS_USERNAME`, `_REMOTE`,
`_BRANCH`, `_DEBOUNCE_SECONDS`), logging and retrying on the next start on failure, so a plaintext Git token
never survives there (#325) and a value nothing reads cannot stop a start
(#644), then loads it.
A start that finds none refuses with
`RegistryStartupError::UnconvertedLegacyInstall` when stored settings still
carry any of those retired Git-lane keys, which only a single-Vault release
wrote: that install is from 2.4.x or earlier, and the
message sends it through a 2.5.0 to 2.7.x release and names
`docs/migrations/legacy-single-vault.md`. Otherwise it writes an empty
registry, after the same purge, whatever `VAULT_PATH` holds. It never reads,
registers, or writes the `VAULT_PATH` folder, and the refusal writes nothing at
all. `HATCHDOOR_EXCLUDE` and the author keys never trigger it, because a
current install could store them too.

**Consumers:** runtime composition calls `vault_migration::prepare_registry`
after the security refusals and before recording the start or opening the
cache, and loads the registry through it; that step consumes `load` and
`initialize_empty`, and live configuration's `remove_stored` and snapshot.
Runtime composition then passes the snapshot on, and
`VaultCollectionRuntime` consumes its safe
projections and resolved paths, and `paths_overlap` to find the retiring
control blocks a newly active Vault waits for (#745); the Vault work executor's managed-Git Git-turn
dispatch (`dispatch_git_turn`) is the one consumer of the crate-private
`https_credentials` accessor, and also resolves `commit_identity` through
`git::config::resolve_commit_identity` before every Git turn. `handlers/vaults.rs`
is the first HTTP consumer of the `add`/`edit`/`enable`/`disable`/`disconnect`
mutation contracts and of `load` for authenticated discovery, including its
explicit `Recovery` state. `ManagedGitScheduler::activate` (runtime
composition's reconcile loop) and Vault collection management's manual
sync/retry and credential-replacement-retry controls consume
`VaultSource::managed_git_poll_interval`. `AppState::vault_archive_prefix`
(Vault mutation's three archive call sites: `handlers/vault_content.rs`,
`handlers/vault_write.rs`, `mcp/tools/write.rs`) consumes `archive_folder`,
falling back to `AppState::runtime_archive_prefix` when absent. Both the HTTP and MCP surfaces reach these
writes through Vault collection management, which owns the
`create_vault`/`edit_vault` request and credential-patch types they share.
Frontend, cache, and search adapters remain separately owned later packets.

Issue #639: an `ExistingGit` `LocalHistory` source on a plain folder (no `.git`
entry and nothing `git2::Repository::open` opens there; a folder inside
another repository counts, and gets a nested repository) is valid. `add` and
`edit` (switching to Local history, not an edit of a Vault already on it at
that folder) create its repository with
`git2::Repository::init` under the registry write lock, after the revision
check and just before the save, with no commit and no `.gitignore` (the
generated files `init_local_repo` ignores can never sit inside a registered
Vault). When the save then fails, the `.git` it created is removed again; no
other writer can have relied on it meanwhile. Modes with a remote still
require a working checkout. `enable` and an ordinary edit never create one:
a Local-history source whose repository went missing (a lost `.git`, an unmounted drive) is
refused as `InvalidSource`. `edit_prepared` is `edit` with a caller step run
at the same point, under the lock, given a `PendingEdit` (the previous
source, the previous commit identity, whether the source identity changed);
a refusal there saves nothing and comes back as `PreparedEditError::Prepare`.
Undoing that step after a failed save is the caller's part. Vault collection
management is its one caller.

The folder listing consumes `load`, `vault_path` and
`ensure_outside_instance_state` to flag registered Vaults and skip folders
that hold instance state. Its `create_folder` (#494) consumes the same three
to refuse a new folder at or inside a registered Vault's root or over
instance state; the registry itself is unchanged.

Removed Vaults (#1041, ADR-61 decision 1, `removed.rs`): `remove` takes a Vault off the
list and keeps its record in `removed-vaults.json` beside it, a private file, its sign-in
for Git included; `removed`, `bring_back` and `forget_removed` read that file and take
from it. `disconnect` keeps nothing and serves a Vault whose creation failed halfway. The
removed file is written first on a removal and last on a return, and a Vault on the list
is never a removed one, so a stop in between costs nothing. `vaults.json` stays as 2.x
reads it. `hold` keeps one Vault still while its folder moves or goes: until the
`HeldVault` is dropped, every other change to that Vault is refused, and only `settle`
changes it. `with_folder` keeps a folder from every other Vault as long. `take_off` undoes an
`add` whose Vault got no owner. `moving.rs` notes a Vault whose folder moves in
`vaults-on-the-move.json`, a private file that is there until the move has ended (`note_move`,
`forget_move`, `forget_move_along`, `moves_under_way`), for the next start of a server that
stopped halfway. Its `Purpose` says why: a gift to somebody else, or a clone set aside for
another Git address (#1073), noted through `PendingEdit::note_move` while the edit has the
write lock. A Vault has one such record at a time. `adding.rs` notes in `vaults-being-added.json`,
a private file too, a Vault that is being added and one that an edit makes a clone (#1077):
who owns it, its entry for the activity record and the folder made for it, as an
`AddUnderWay`. `note_add` comes before that folder is made and before the list is saved,
`forget_add`, or `forget_made` after an edit, once the people files have it, and
`adds_under_way` is for the next start, which puts a note it cannot read aside
(`set_adds_aside`).
`add_as` is `add` with an ID from `new_vault_id`, which the note needs before the list has
the Vault. `unfinished.rs` reads and writes both files.

**Coordination paths:** `src/lib.rs` exports the boundary; `src/server.rs` and
`src/app_state.rs` construct and retain it; `/data/state` deployment
persistence and later management adapters require their own declared work
packets.

**Invariants:** the registry is the sole Hatchdoor-owned Vault-definition
authority; immutable IDs are UUID v4 map keys; revision conflicts save nothing;
names are unique case-insensitively; canonical Vault paths never overlap and
disabled definitions continue reserving them, and the refusal
(`VaultDefinitionError::PathOverlap`) carries a `VaultPathOverlap` naming the
colliding Vault, its enabled state, the `VaultPathRelation` and a count of any
further colliding Vaults, never another Vault's folder (#495);
identity-bearing changes require a disabled definition plus explicit
same-Vault confirmation; readable
non-writable directories remain valid; disconnect deletes no files or Git
state; HTTPS credentials persist only in the private registry record and never
appear in projections, debug output, errors, status, or repository URLs, and
`remove_stale_temporary_files`, run once at startup before the registry
loads, deletes and logs any `.<registry>.<pid>.<nonce>.tmp` copy a crash
between write and rename left beside it (#640);
recovery retains the original bytes; Vault contents remain authoritative
Markdown and SQLite remains disposable (ADR-01); the store adds no service,
framework, or speculative trait (ADR-02/13); filesystem behavior assumes no
runtime shell and remains usable by the rootless image (ADR-12).

**Validation:** `cargo test vault_registry`, `cargo test vault_migration`,
`cargo test runtime_config`, `node scripts/check-module-map.mjs`, followed by
the full backend checks.

### Vault durable runtime state

**Kind:** infrastructure/persistent operational state.

**Owned paths:**

- `src/vault_runtime_state.rs`
- `src/vault_runtime_state/tests.rs`

**Public contract:** `RUNTIME_STATE_SCHEMA_VERSION`,
`RUNTIME_STATE_FILE_NAME`, `VaultRuntimeStateStore` (`new`,
`beside_registry`, `last_git_turn`, `record_git_turn`, `forget`),
`GitTurnRecord`, `GitTurnOutcome`, and `format_timestamp` — the RFC 3339 UTC
seconds-precision shape shared with `vault_management`, so a timestamp reads
identically whether it came from this file or from the live countdown. The
versioned `state/vault-runtime.json` format: one Git-turn record per Vault,
keyed by Vault ID, each holding the wall-clock `completed_at`, the `outcome`,
and a `code` and already-redacted `message` written for a failure — carried so
a restarted instance republishes the same sentence the previous process showed
rather than falling back to a generic one. `GitTurnOutcome::Failed` owns those
two details, so no caller above the file boundary can hold a failure without
them; a stored record missing either still loads, with the fallback applied
once, where the file is read.

**Consumers:** Git synchronization (`git::ManagedGitScheduler`, which reads a
Vault's record once per activation and writes one after every
interval-arming turn), the runtime composition root, which resolves the store
beside the registry, and Vault collection management, for `format_timestamp`
and, at the start of the server, to `forget` the turn of a Vault whose change of address a stop
cut off (#1073). No HTTP, MCP, or frontend consumer reads this file directly: a status
read renders the scheduler's in-memory clock instead.

**Invariants:** this file records disposable operational state, never
configuration or credentials, and carries no revision or concurrency contract
of its own — a poll can rewrite it without disturbing the Vault collection or
a client's `expected_registry_revision`. Losing it costs one extra Git turn
per Vault, so a missing, unreadable, or unparseable file reads as "no record"
and never blocks startup. Every read-modify-write (`record_git_turn`,
`forget`) is serialized by one lock that clones of a store share, and the
file is replaced by write-to-temporary-then-rename in its own directory, so
a record and a forget cannot undo each other and no reader sees a partial
file (#326); a file whose `schema_version` exceeds this build's
is read as "no record" and, unlike a corrupt one, is never overwritten, so a
downgrade cannot destroy a newer build's state. Records are written whole
through the parent directory's creation, hold owner-only content by way of the
same state directory, and only interval-arming outcomes are stored — a
transient failure's backoff stays process-local by design. Vault contents
remain authoritative Markdown and SQLite remains disposable (ADR-01); the
store adds no service, framework, or speculative trait (ADR-02/13).

**Validation:** `cargo test vault_runtime_state`,
`node scripts/check-module-map.mjs`, followed by the full backend checks.

### Instance state

**Status:** Added by #424 (ADR-40 decision 6, ADR-42); the last agent
connection added by #426.

**Kind:** infrastructure/persistent operational state.

**Owned paths:** `src/instance_state.rs`.

**Public contract:** `INSTANCE_STATE_SCHEMA_VERSION`,
`INSTANCE_STATE_FILE_NAME`, `UNRECORDED_UPGRADE_FROM`,
`InstanceStateStore` (`new`, `beside_registry`, `path`, `record_start`,
`last_version`, `section`, `write_section`), `VersionRecord` (`current`, `previous`,
`fresh_install`, `after_start`, and a `Default` of the running version with no
history), `base_version`, which reads `2.8.0 (dev abc123)` as `2.8.0`,
`InstanceStateStore::remove_section`, which drops one section and writes
nothing when it is not there (#477), `AgentConnection` (`name`, `connected_at` in RFC 3339 UTC),
`AgentConnectionLog` (`load`, `latest`, `observe`, `save`, and a
`Default` that keeps the record in memory only), and `clean_client_name`, the cleaning a stored client name gets, answering `None` when nothing is left, which Git synchronization uses for a write's origin (#570). The versioned `state/instance.json` format: a
`schema_version` beside named sections, each a JSON value owned by one
feature. `versions` is this module's own: `current`, `previous` and
`fresh_install`, all base versions. `previous` moves only when the base
version changes; with no record, a registry or stored settings on disk means
an upgrade from `UNRECORDED_UPGRADE_FROM` (2.7.0), with no previous version
when the running one is 2.7.0 itself, and neither means a fresh install of the
running version. `last_agent` is this module's too: the last MCP client's
cleaned name and the time of its call. `observe` updates it in memory and
reports a save as due only when the name changed or a minute has passed since
the last save. Other sections belong to the features that write them through
`write_section` (#425): `was_public` (#1053) is the people module's, and the one a demo writes.

**Consumers:** the runtime composition root, which reads whether the install
existed before `vault_migration::prepare_registry` can write a registry,
records the start once that step succeeds, and holds the record in
`AppState::instance_versions`, and
through it `src/handlers/whats_new.rs`; the composition root also loads
`AppState::agent_connections` from the same store, which
`src/mcp/adapter.rs` feeds on every tool call and `src/settings.rs`
reads.

**Consumed dependencies:** `config::version_string` for the default record.

**Invariants:** bookkeeping, never configuration or credentials (`environment_settings` holds fingerprints of settings that are no secret, #1044): a missing or
unreadable file reads as "no record", and `record_start` never fails, logging a
write it could not make and returning the record it computed, so a state
directory that cannot be written never blocks startup. A file whose
`schema_version` exceeds this build's is treated as no record and never
written. Every read-modify-write is serialized by one lock that clones share,
and the file is replaced by write-to-temporary-then-rename in its own
directory. It never touches a Vault and never contacts the network. The last
agent record holds only a client name, cleaned of control and invisible
formatting characters and cut to 100 characters, and a time: never tool names,
arguments, results, addresses or tokens. A save that fails is logged and the
record stays in memory.

**Validation:** `cargo test instance_state`, `cargo test
server::tests::a_start_with`, `node scripts/check-module-map.mjs`, followed by
the full backend checks.

### Update check

**Status:** Added by #425 (ADR-39).

**Kind:** infrastructure/background capability.

**Owned paths:** `src/update_check.rs`.

**Public contract:** `UPDATE_CHECK_SETTING` (`HATCHDOOR_UPDATE_CHECK_ENABLED`,
off by default), `CHECK_INTERVAL` (a day), `TICK_INTERVAL` (a minute),
`FetchLatest` (the seam tests replace: returns the latest release's tag),
`github_latest_release` (the real request), `UpdateChecker` (`new`, `tick`),
`spawn`, `status`, and the wire types `UpdateCheckStatus` (`enabled`,
`checked_at`, `update_available`) and `LatestRelease` (`version`,
`release_url`). The `update_check` section of `state/instance.json`, written
through `InstanceStateStore::write_section`: `checked_at` (the last attempt,
RFC 3339 UTC) and `latest` (the last check's answer, `None` after a failure,
so a failed check shows no banner). `status` reports `update_available` only while the setting is on and
the stored version is newer than the running base version.

**Consumers:** runtime composition spawns it with the live configuration,
the instance state store, the instance's clock and `github_latest_release`,
never in demo mode;
`src/settings.rs` serves `status` as the settings response's
`update_check`, read from the store beside the registry; the frontend Update
banner reads that field.

**Consumed dependencies:** Live configuration foundation (the setting, read
per tick), the instance's `Clock`, Instance state (`InstanceStateStore`, `base_version`),
`config::version_string`, `ureq` (ADR-39, native TLS with system trust,
including `SSL_CERT_FILE` on Linux).

**Invariants:** no request at all while the setting is off; at most one
request a day, plus one at the first tick after the setting is switched on,
and never more than one a minute even when the state file cannot be written;
the request is one `GET` to GitHub's latest-release API for this repository
with the user-agent `Hatchdoor`, no version and nothing about the instance; a
failure is logged at info and tried again a day later; the release link is
built from the parsed version on this repository's release page, never taken
from the response, and a tag that is not three plain numbers is never offered;
nothing is downloaded or installed. Tests use only local fixtures.

**Validation:** `cargo test update_check`, `cargo test outbound_https_trust` on Linux, `cargo test handlers::settings`,
followed by the full backend checks.

### People and access

**Status:** Added by #1034 (ADR-58, ADR-61, ADR-62). Later tickets of the 3.0
people programme extend it: codes and password rules (#1035, built), the "You" page
(#1036, built), adding people (#1037, built), getting back in (#1038, built), access to Vaults (#1039, built), groups (#1040, built), home folders (#1041, built), agent keys (#1042, built), the levels manage and admin of one (#1043, built), who did what (#1044, built), wrong guesses (#1045, built), the Security page and the rules for signing in (#1046, built), the outside sign-in service (#1047, built), that service as the only way in (#1048, built), its sign-out message, changing it and removing a tie (#1049, built), the update from 2.x and the way back (#1050, built), the token its agents shared (#1051, built).

**Kind:** core/security. The fifth core beside those of ADR-19.

**Owned paths:**

- `src/people/mod.rs`
- `src/people/activity.rs`
- `src/people/actor.rs`
- `src/people/agent_keys.rs`
- `src/people/authenticator.rs`
- `src/people/circles.rs`
- `src/people/common_passwords.txt`
- `src/people/device.rs`
- `src/people/demo_person.rs`
- `src/people/doer.rs`
- `src/people/files.rs`
- `src/people/fingerprint.rs`
- `src/people/getting_back_in.rs`
- `src/people/groups.rs`
- `src/people/homes.rs`
- `src/people/invite.rs`
- `src/people/managing.rs`
- `src/people/one_time_link.rs`
- `src/people/old_web_token.rs`
- `src/people/own_page.rs`
- `src/people/password_rules.rs`
- `src/people/refusals.rs`
- `src/people/rules.rs`
- `src/people/saved_copies.rs`
- `src/people/security.rs`
- `src/people/server_settings.rs`
- `src/people/service_exchange.rs`
- `src/people/service_sign_out.rs`
- `src/people/setup_link.rs`
- `src/people/sign_in_name.rs`
- `src/people/sign_in_service.rs`
- `src/people/tests.rs`
- `src/people/was_public.rs`
- `src/people/tests/agent_keys.rs`
- `src/people/tests/getting_back_in.rs`
- `src/people/tests/groups.rs`
- `src/people/tests/home_folders.rs`
- `src/people/tests/manage_and_admin_keys.rs`
- `src/people/tests/managing.rs`
- `src/people/tests/other_peoples_vaults.rs`
- `src/people/tests/own_page.rs`
- `src/people/tests/own_vaults.rs`
- `src/people/tests/saved_changes.rs`
- `src/people/tests/security.rs`
- `src/people/tests/demo_person.rs`
- `src/people/tests/was_public.rs`
- `src/people/tests/service_change.rs`
- `src/people/tests/service_on_links.rs`
- `src/people/tests/service_sign_out.rs`
- `src/people/tests/service_without_a_password.rs`
- `src/people/tests/sign_in_service.rs`
- `src/people/tests/stand_in_service.rs`
- `src/people/tests/stopped_adds.rs`
- `src/people/tests/stopped_moves.rs`
- `src/people/tests/update_from_2x.rs` (with the records 2.5.0, 2.8.0 and 2.12.0 left on disk, in a folder beside it)
- `src/people/tests/wrong_guesses.rs`
- `src/people/tests/token_from_2x.rs`
- `src/people/tests/vault_access.rs`
- `src/people/tests/who_did_what.rs`
- `src/people/tie.rs`
- `src/people/token_from_2x.rs`
- `src/people/vault_access.rs`
- `src/people/wrong_guesses.rs`

**Public contract:** `PeopleAccess` (`open`, `open_for_a_demo`, `of_a_demo`, `begin_with_demo_person`, `visitor`, `demo_person`, `demo_choices`, `pick_demo_person`, `note_demo_began`, `note_demo_stopped`, `tell_admins_it_was_public`, `looked_at_public_demo`, `standing`,
`offer_setup_link`, `check_setup_code`, `takes_the_old_web_token`, `setup_code_for_the_old_token`, `end_sharing_of_gone_vaults`, `finish_setup`, `sign_in`, `actor`,
`sign_out`, and for a person's own page `own_page`, `prove`, `change_password`, `add_password`, `remove_password`,
`offer_authenticator`, `replace_authenticator`, `give_up_code`,
`end_sign_in`, `end_other_sign_ins`, `settle_notices`, for the people of the
instance `list`, `add_person`, `invite_again`, `rename`, `set_admin`,
`remove_person`, `make_reset_link`, `cancel_reset_link`, `remove_authenticator`,
for an invite link `check_invite` and `join`, for a reset link `check_reset`,
`prove_for_reset` and `finish_reset`, and for access to Vaults `vaults_of`,
`vaults_of_agent`, `vaults_of_a_visitor`, `share_vault`,
`stop_sharing_vault`, `own_added_vault` (with `finish_add` for the next start, from what `VaultAccess::adding` said, #1077), `note_clone`, `cloned_into`, `owner_of`,
`ready_to_own`, `give_vault`, `vault_removed`, `vault_came_back` and
`vault_files_deleted`, `vault_forgotten`, for groups `add_group`,
`rename_group`, `remove_group`, `put_in_group` and `take_out_of_group`, and for home
folders `home_folders`, `home_of`, `prove_admin` and `admin_in_person`, for the record `vault_changed` (with its
`VaultChange`), `settings_changed`, for the Security page `security`, `has_security_news`,
`saw_security`, `sign_out_person`, `sign_everyone_out`, `longest_sign_in` and `give_a_new_code`, for the outside sign-in service `connect_service`, `change_service`, `disconnect_service`, `hear_a_sign_out`, `untie_person`, `begin_with_service`,
`offered_service`, `go_straight`, `leave_to_sign_in`, `leave_to_tie`, `leave_to_set_up`, `leave_to_join`, `leave_to_prove`, `come_back`, `sign_in_with_the_code` and `untie`, `record_changes_in_the_environment` and `activity` (with its `Circle`), and for agent keys `agent_behind`,
`agent_with`, `note_for`, `token_from_2x_ends`, `make_key`, `change_key` and `cancel_key`), `Doer`, `Told` (`Refused::told`), `Agent`, `KeyLevel`, `NewKey`, `KeyChange`, `KeyVaults`,
`MadeKey`, `ListedKey`, `NoticedKey`, `Holder` (the person
or the group a grant is to), `AddedGroup`, `VaultAccess` (`reach`,
`allows`, `reads`, `runs_the_instance`, `chooses_folders`, `adds_vaults`, `who_has_access`, `doer`, `names` (`MadeBy`: a person, an agent with its key, or the key of 2.x alone), and for an agent `agent` and
`key_has`) with `Level`, `Need`, `Reach`,
`Denied`, `WhoHasAccess` and `NamedVault`, `OwnPage`,
`PeopleList`, `Added`, `OneTimeLink`, `Invited`, `Joining`, `GettingBackIn`, `Resetting`,
`NewPassword`, `Standing`, `Actor` and `PersonRef`, `Caller`, `NewSignIn`,
`Credentials`, `NewAuthenticator`, `Key`, `WrongCode`, `Refused`, `SecurityReport`, `PasswordAlone`, `SignInService`, `NewService`, `ServiceReport`,
`Departure`, `CameBack`, `Arrived`, `HalfWayIn`, `CodeAlong`, `ListedTie` and `TRIP_LASTS`, the rules for signing in (`SignInRules`, `SECOND_STEP`,
`SECOND_STEP_CHOICES`, `SIGN_IN_DAYS`, `LONGEST_SIGN_IN_DAYS` and `days`), `print_fresh_setup_link` and `print_reset_link` for the
commands on the server, and `saved_copies` (`left_by_2x`, `note_a_fresh_start`, `save` with its `Record`), which runtime composition calls before the Vault list or anything else is written, and `came_from_2x` and `nobody_is_on_file`, which `src/settings_place.rs` asks. On disk, in the state folder: `people.json`, `sign-ins.json`,
`vault-access.json` and `agent-keys.json` (versioned, replaced whole in one step), `activity.jsonl` (one JSON object per
line, only ever added to), `reset-links.json` (written by the command alone),
`sign-in-service.json` (the service an admin connected in the web app, with its secret),
`setup-link.txt` and `setup-link-fresh.txt`, all mode 0600, `saved-copies/<version>_<moment>/` with the 2.x record as it was before an update (mode 0700, the three newest kept, #1050; it holds Git tokens and can hold the MCP token of 2.x, readable), and six sections of `instance.json`: `was_public`, when the instance was a demo (#1053), `began_with_people`, written before the first Vault list of an instance that never ran 2.x (#1050), `people`, which says the people files
were written once, `sign_in_rules`, the rules for signing in as the last start or save left them (#1046), `sign_in_service`, the service as the last start or change left it, with a slow fingerprint of its secret (#1047), and `environment_settings`, the live settings the last start knew, each with a
fingerprint of the value the environment gave it (#1044).

`actor` is the one place that turns a presented credential into an `Actor`,
and nothing outside the module can build one. A door hands over what it was
given and maps the answer; it decides nothing. Every change is made together
with its activity record entry, which is also a log line (`Activity: ...`).

Nobody gets in on a password alone (#1035). `finish_setup` and `sign_in` look
at the name and the password first, then answer `Refused::CodeNeeded`, or
`Refused::AuthenticatorNeeded` with a new key for someone who has none on file,
or take the six digits. A new key is not kept anywhere until it comes back with
a code made from it. `authenticator.rs` owns the codes (RFC 6238, SHA-1, 30
seconds, one step either way, each code once) and the three forms of a key;
`password_rules.rs` owns what a new password needs, for every place one is
chosen, with the list in `common_passwords.txt` (`THIRD_PARTY_NOTICES.md` says
where it comes from). A sign-in made without the second step (`second_step` in
`sign-ins.json`) does not stand. `actor` takes whether the person is there:
`auth::actor_of` says no for an event stream and for a request with
`X-Hatchdoor-Unattended`, which `api/api.ts` sends from a page nobody has
touched for ten minutes (`lib/unattended.ts`, which outlives a reload the page
does by itself), so that a forgotten tab does not keep a sign-in going.
The guards of `auth.rs` also refuse a request whose `X-Hatchdoor-Person` names
another person than its sign-in does (#1062). `api/api.ts` sends the page's
`appPerson()` there, since a browser can be signed in as somebody else by then,
at another port of the same host too, where no tab hears of it.

A person's own page (#1036, `own_page.rs`) works on the actor's person alone.
`Records::proved` is the one check before a sensitive change (ADR-58 decision
6), for every later change on that list too: it takes the proof sent, or one
given on the same sign-in in the last 15 minutes. A right proof is saved on its
own, so it counts even when the change is refused. `change()` refuses whatever
would leave a person who had a way in with none. A changed password, a changed
authenticator app and a first sign-in from a new device leave a `Notice` on the
person, shown on every device but the one that did it until the person settles
it: for all devices from one that is `vouched_for`, the very first or one a
vouched device settled the notice of as the person's own doing, and otherwise for itself alone while a
vouched one signed in during the last 30 days. The very first device leaves none. A device is known by the mark in a
cookie of its own (`hatchdoor_device_<mark>`), kept as a fingerprint, the last
50 of them. `device.rs` turns a `User-Agent` and an address into words, and says
`proxy` for a request from a home address that carries a forwarding header, until
a trusted proxy can be named (#1045).

Managing people (#1037, `managing.rs`) is an admin's. `Records::admin_behind` is
the one check, made again in the step that makes the change, because the role can
go while a request waits. `change()` refuses whatever would leave the instance
without an admin, so no caller checks that. Making or unmaking an admin, a
removal included, asks for the proof above. A sign-in name is compared without
capitals against every name on file, the earlier names of everyone and the names
of removed people included, and `free_name` is the one place that says whether it
can be given out. Someone who joined and is removed keeps their record with the
names and loses the ways in, the authenticator, the devices and the notices;
someone who never joined leaves no record.

An invite link (`invite.rs`) is a random code on the person's record, kept as a
fingerprint, for 7 days. A person has not joined for as long as the record has
one (`Person::has_joined`), and `join` takes it away in the step that saves the
way in. `check_invite` changes nothing. Every dead link gets `Refused::DeadInvite`.

After a demo (#1053, `was_public.rs`, ADR-63 decision 13) the admins hear that the
instance was public. `serve` notes in `instance.json` when a demo begins to answer, after every
refusal to start, and when it stops. The next ordinary start ends that time, puts a `public_demo`
notice and what Security shows on the record of every admin, and only then forgets what was
untold. With nobody set up, the setup does it. A restart as the same demo person goes on with
the same time. A demo that was cut off counts as public until the next ordinary start. Neither a
visitor nor somebody who is no admin gets any of it in an answer.

Getting back in (#1038, `getting_back_in.rs`) is for somebody else only:
`require_admin_over` refuses an admin who picks themselves. An admin's reset link
is on the person's record like an invite, for 24 hours; the command's is in
`reset-links.json`, which the server reads and never writes, and
`Person::spent_server_link` remembers that one of those was used, replaced or
cancelled. `Person::live_reset` is the one place that says which link counts, and
every other gets `Refused::DeadReset`. `prove_for_reset` takes the code of the
person's app and gives a proof for 15 minutes, a fingerprint on the link, and
`finish_reset` refuses a password without it (`Refused::PhoneProofNeeded`). A link
from the command, and one for a person without an app, has them add an app in place of the proof.
`Person::use_authenticator` is the one way to set or remove an app, because it
also ends such a proof. Using a link ends every sign-in of that person in the
step that saves the password. `one_time_link.rs` holds what an invite and a reset
link share. A notice says which admin was behind it (`by`), and which agent when it was one of the
person's own (`by_agent`, the name of its key, #1101), and an entry in the
activity record can name the server in place of a person (`EntryActor`).

`circles.rs` (#1044) is the one reader of `activity.jsonl` for a person. `activity` answers a
`Circle` for a person: everything for an admin, the entries about a Vault they own
now, or those about themselves. It decides with the records of the moment, hides what
names a Vault the reader does not see, and leaves out where somebody else was. No
door calls it yet. `is_done_to_oneself` matches every `Action`, so a new one does not
compile until somebody says whose it is. `record_changes_in_the_environment` runs once per
start and writes the entry for settings that changed in the environment. An entry for a
Vault's changed settings names them as the API does (`VaultChange::Settings`), never
what they are set to.

Access to Vaults (#1039, `vault_access.rs`) is ADR-59's table for people. A door
gets a `VaultAccess` for its caller and hands it to a core. No Vault core can be
built without one: `VaultReads`, `VaultReadCore`, `VaultSearchCore`, the mutation
core and `VaultCollectionManagement` each ask it what the caller `Need`s, and turn
`Denied::Unreachable` into the `vault_not_found` of a Vault that does not exist.
Background work reads the Vaults without a core and has no actor. `reach` answers
from memory at the moment of the question, so a grant that ended counts at once,
also for an open event stream, which asks again before each event. An admin
manages every Vault and reads one only as its owner or through a grant. A
demo's visitor reads what its demo person reads, and all while nobody is picked (ADR-63). `setup` makes the first admin the owner of every Vault listed, and so does the first
start with owners on an instance that already has people. An owner is no grant, so
`Refused::OwnsTheVault` keeps them in their own list. Removing a person ends their
grants and leaves their Vaults without an owner, in the step that removes them.

Home folders (#1041, `homes.rs`) are on the person's record as `home_folder`, the name of
the folder and never a path. It is the sign-in name the person was added under and no
rename changes it. `make_homes_of_the_new` makes the folder in the step that adds the
person, and `make_missing_homes` at the start, for everyone added while there was no
people folder. `home_of` answers for the caller of a `VaultAccess`, and for an
agent that is its person. A Vault's entry in `vault-access.json` has `cloned_into`, the
folder Hatchdoor cloned a repository into for it, which counts only while the Vault is
still on that folder. Removing a Vault ends its grants and keeps its owner on file, for
when an admin brings it back. `give_vault` changes the owner and no other grant.

Agent keys (#1042, `agent_keys.rs`) are in `agent-keys.json`, apart from the people because
the moment of a key's last use is saved there, at most once a minute. `agent_behind` turns
a presented secret into an `Agent`, which only this module makes, and counts as a use;
`agent_with` finds one by the key's ID, for a transfer link it asked for, and does not.
`vaults_of_agent` gives the same `VaultAccess` a person gets, bound to the key: `reach` is
worked out at each question from the key and its person as they are then, the lower of the
two levels, and nothing at all once the key is cancelled or has ended.
`Denied::KeyNotAtThisLevel` names the level the key has and the one it takes, and its
person's own when that is what falls short. Making a key, a higher level and
wider Vaults ask for the proof above; `change_key` decides which change does. Each change
is in the activity record with what the key could do before and after, and leaves a
`Notice` like a changed password, also when an admin did it. Removing a person removes
their keys in the step that removes them. A picked Vault its person does not reach is
answered as one that does not exist when it is picked, and left out when keys are listed.

Manage and admin keys (#1043). Whoever makes a change to people, groups, keys or access is a
`Doer` (`doer.rs`): a person signed in, or an agent with the most its key does now, which
is reading while agents may not change notes. The cores take one in place of an `Actor`,
so a door adds no rule of its own. `require_admin` lets a person who is an admin and an
admin key through, `spares_admins` keeps an agent off every admin, and `prove_by` asks an
agent for no code. For agent keys `may_change_keys_of` lets an admin key through to its own
admin too, and `spares_admin_keys` keeps an agent off every admin key as it is now (#1101). `set_admin`, `prove_admin` and `admin_in_person` take a person alone. A
manage key manages the Vaults its person owns; an admin key manages every Vault and reads
only what its admin reads. A Vault an agent adds joins the picked list of its key in the
step that records the owner. `accept_admin_key` holds the rules of an admin key: an admin's
own agent, every Vault, an end within a year. `set_admin` cancels a person's admin keys in
the step that takes the role away. `refusals.rs` has the code and the words of every
`Refused`, for the web and for MCP alike.

The token of 2.x (#1051, `token_from_2x.rs`) is an agent key that only ever gets less.
`PeopleAccess::open` takes it in `LeftBy2x` and makes the key at the first start alone, in the
step before `people.json`, so its end counts from there whatever comes later. It has the slow
fingerprint of a password, and `is_the_token_of_2x` takes that slow work only for a secret no
other key has, in a turn with the passwords; `SeenToken` remembers the answers until a restart.
`person_id` is empty until `finish_setup` gives it to the first admin, and `open` gives it when a
crash came in between. `KeyOnFile::may_become` refuses every change that gives it more.
`Agent::person` is `None` for it always, so a commit and an entry (`EntryActor::KeyAlone`) name
the key and no person. `chooses_folders` lets it name a folder while it is at manage, reaches every
Vault and belongs to nobody or to an admin; the mount check stays in the Vault management core.

Groups (#1040, `groups.rs`) are lists of people in `people.json`, so removing a person
and taking them out of their groups is one write. An admin alone changes them; everyone
sees them all through `list`. A grant is to a `Holder` and names a group by its ID, so a
rename touches no grant and one left to a group that is gone opens nothing. `reach` takes
the highest of a person's own grant and those of the groups they are in, at the moment of
the question. Nothing turns a group's grant into personal ones. A door goes through
`vault_management::add_person` and `change_group`, which also tell open event streams that
access changed.

Wrong guesses (#1045, `wrong_guesses.rs`): every place that takes a password, a code,
an agent key or the code of a link asks `WrongGuesses` first, or once it knows the
secret is wrong for the two that nobody can guess. It counts per address (an IPv6
one by its /64), per sign-in name, and per person's own device or reset link, and
answers with how long to wait, never with a lock. A try holds its place in the
window until it is known what it was, so a burst gets no further than one after the
other. Somebody who showed they are no stranger waits for their own guesses only. The running
windows live in memory, a name in them as a salted hash; the counts of each day are the
`wrong_guesses` section of `instance.json`, for 30 days. The module also writes the
`Security:` log lines, whose format the manual promises. A new route that takes one of these
secrets has to go through it.

`save_change` writes the people files in the order a crash between them
leaves harmless: sign-ins that end first, the people next, new sign-ins last.

A setup link works once and for 24 hours, and only while nobody is on file. The
server writes `setup-link.txt` and the command `setup-link-fresh.txt`, so the
two programs never write one file; the command's link is the one that counts for
as long as it works. A sign-in ends 30 days after it was made, or fewer where an admin says so, and after a day
without use when the person did not ask to stay signed in. Its last use is
saved at most every ten minutes.

The rules for signing in (#1046, `rules.rs`) are the live settings `SECOND_STEP` and
`SIGN_IN_DAYS`, read at the moment of the question. `SignInRules` is the one place that says
who needs a code and how long a sign-in lasts. `follow_settings` ends the sign-ins that a
shorter length leaves too old, after a save and at a start. A person is let off when the rule
says so, they are no admin, they have no app on file, and the password they just typed has 15
characters or more, since only its fingerprint is kept.

The Security page (#1046, `security.rs`) is an admin's. Its events come from the entries
of the activity record that are about who can get in, kept in memory, and from the days in
the counts of wrong guesses on which one name had `guessing_from` or more. A name that is
nobody's is only ever a number. `Person::saw_security_at` is until when an admin has seen
them. No answer gives the devices of somebody else.

The outside sign-in service (#1047, ADR-58 decisions 13 and 14) is four files.
`sign_in_service.rs` holds its settings, from the environment or else from
`sign-in-service.json`, and `Records::service` is the one that counts, so a change of it
is one step with what it does to people. A service is known by its address. `begin_with_service`
compares it at each start with the last one. `SHIPPED_STRONG_WORDS` says
where each word was read. `service_exchange.rs` is the only code that talks to the service
(OpenID Connect's code flow with PKCE): it checks the signed statement itself, with `ring`,
and answers with an `Account` or a `Fault`. `tie.rs` is the person's side: a trip leaves
with a cookie that holds its secrets and comes back within `TRIP_LASTS`. The server remembers
one with an `Errand` (#1048): to connect an account or to prove who somebody is, which end once and
only for the sign-in they began with, or to come in on a setup or invite link, whose code stays on the
server and is checked again at the end. A proof counts when the signed statement says that the sign-in
came after the trip began. The account
that came with it is looked up by the service's address and permanent identifier alone.
Its outcome is `Arrived`: signed in, a code still needed (`HalfWay`, kept in memory), a
stranger, for whom nothing is made, a tie on the person who began the trip, or their proof. A tie is a
`WayIn` like a password, so `change()` keeps the last one that lets somebody in, and one
that waits does not count as that. `SignIn::through` remembers the service of a sign-in,
whether it vouched for the second step, its own code for it and its identifier of the account.
`service_sign_out.rs` (#1049) goes by the last two when the service says that somebody signed out
there: it takes the messages one at a time, remembers each until it runs out, and asks for the
service's keys again at most once every ten seconds, or one second after a failure. A message about the
person alone counts for sign-ins the service vouched for before it, and `change()` refuses a new one that a remembered message is about. `Records::end_those`
ends sign-ins by a rule and gives whose they were, for that and for a service that moves or goes; its
callers write the entries. `offered_service` gives
the session answer the service's name and whether the web app goes straight there, `go_straight` sets
that, and `add_password` and `remove_password` are in `own_page.rs`.

**Consumers:** runtime composition (`AppState::people`, `--setup-link`, `--reset-link`), the Vault
read, search, mutation and management cores (`VaultAccess`), Web
authentication, `src/handlers/people.rs`, `src/handlers/own_page.rs`,
`src/handlers/people_page.rs`, `src/handlers/security.rs`, `src/handlers/sign_in_service.rs`, `src/handlers/groups.rs`, `src/handlers/agent_keys.rs`,
`src/handlers/transfer.rs`, `src/settings.rs` and `src/mcp/` (`Agent`, its `VaultAccess`, and in
`mcp/tools/managing.rs` the changes to people, groups and keys).

**Consumed dependencies:** `clock::Clock`, `home_folders::HomeFolders`, `vault_registry` (`VaultId`, and `AddedBy` for an add that a start has to finish), `InstanceStateStore` (the `people`,
`environment_settings`, `sign_in_rules`, `sign_in_service`, `wrong_guesses` and `was_public` sections), `arrival` (`is_home`, `network_of`), `runtime_config` (`ConfigSnapshot`, which settings the environment pins and the rules for
signing in, and `RuntimeConfig`, read again in the step that follows a save), `auth::constant_time_eq`, `folder_listing::is_plain_name` and
`instance_state::is_invisible_format` for the sign-in name,
`instance_state::clean_line` for the device, `argon2`, `blake3`, `ring` (HMAC-SHA1, and the signatures of the outside service), `ureq` (native TLS with system trust, no redirects, ten seconds), `qrcodegen`, `getrandom`,
`unicode-normalization` and `chrono`.

**Invariants:** no password and no sign-in code on disk or in a log, only
fingerprints (Argon2id for a password, BLAKE3 for a random code, an agent key's
secret included, which only the answer that makes it holds); the setup link,
the key of a person's authenticator app, in `people.json`, and the client secret of the
outside sign-in service are the secrets
kept readable, and never logged. The outside service makes nobody, an admin of nobody and
no group, and nobody is matched by a name or an email address. A wrong name, a wrong
password and a removed person get one answer after the same work. Damaged or
missing people files are never overwritten and let nobody in: files gone after
they were first written are damage, not a fresh install. Wrong guesses are not
in the activity record. A demo writes none of these files. It reads them only with a demo
person, once at its start, and refuses to start when they are damaged or missing or nobody
has the name in `HATCHDOOR_DEMO_PERSON`. A visitor is an `Actor` of its own kind, which
reaches what the demo person reaches and changes nothing: every change is refused with
`Refused::Demo` before a proof is asked (#1052). An agent key cannot remove the demo person. The module
answers from memory, but for the command's reset links and the activity record, which it reads from disk
off the async threads before it holds any lock, or in the queue of changes, and for the
outside service, which it asks before it takes the lock of a change, a few trips at a time;
the server is the only writer of the people files.
The module takes its own slow work off the async threads (ADR-19): a password
check, four at a time whether or not its caller still waits, and every write.
No request waits for a write: changes queue behind a lock of their own, and the
one every request takes is held only to read or swap what is in memory. A
sign-out ends the sign-in also when the disk refuses the change.

**Coordination paths:** `src/server.rs`, `src/app_state.rs`, `src/auth.rs`,
`src/handlers/people.rs`, `src/handlers/own_page.rs`,
`src/handlers/people_page.rs`, `src/main.rs`, and
`scripts/dev-person.mjs`, which copies the file names, the names of both cookies, the `people` section, how a code is
worked out and the refusals `authenticator_setup_needed` and
`wrong_authenticator_code`. The manual reads the layout of `people.json` too:
its page on getting back in finds the names there by the field `sign_in_name`.
`scripts/smoke-install.sh` runs both commands in the image.

**Validation:** `cargo test people`, router tests, `node --test
scripts/dev-person.test.mjs`.

### Web authentication

**Kind:** infrastructure/security.

**Owned paths:** `src/auth.rs`.

**Public contract:** the guards in front of the web routes. `require_sign_in`
lets a signed-in person through and puts their `Actor` and their `VaultAccess`
(#1039) among the request's extensions, as the two attachment guards do.
`admit_a_visitor` leaves a demo visitor's `VaultAccess` there instead, and with a demo
person the visitor's `Actor` too, and
`require_admin`, behind `require_sign_in`, lets only an admin through to the
instance settings, the model setup and the folders of the server. `require_sign_in_or_agent_key` (attachment upload) and
`require_sign_in_or_reading_key` (asset read) also take an
agent key. `refuse_changes_from_other_sites` stands in front of all of them.
`actor_of` answers who a request's cookie belongs to, for the public manual
routes (`src/handlers/docs.rs`), which show private pages without gating the
route, and for `GET /api/v1/session`. Crate-internal: `presented_device_marks`
and `device_cookie`, for the cookie `hatchdoor_device_<mark>` that tells a known
browser from a new one and signs nobody in (#1036), and `presented_sign_ins`,
`sign_in_cookie` and `signed_out_cookies`, the one reader and the writers of the
cookie `hatchdoor_sign_in_<mark>` (`HttpOnly`, `SameSite=Lax`, `Path=/`; ADR-58
decision 10). A sign-in over HTTPS has one of its own,
`__Host-hatchdoor_sign_in_<mark>` with `Secure`, and each counts over its own
kind of connection only (#1045). `TripCookie` is the same for
`hatchdoor_trip_<mark>`, which lasts as long as a trip to the outside sign-in service (#1047). The mark is the start of the first
person's ID, because cookies ignore the port and two instances can share a host
name. Also `bearer_credential` and
`presented_bearer`, the one parser of `Authorization: Bearer`, for `/mcp` and
the two attachment guards (scheme matched case-insensitively, any spaces or
tabs after it). A sign-in travels in the cookie alone, never in a header of
its own or an address.

Every authentication `401` Hatchdoor sends carries `X-Hatchdoor-Auth: required`
(`AUTH_REQUIRED_HEADER`), which a refused sign-in (`src/handlers/people.rs`), the
private manual pages and MCP's key gate (`src/mcp/auth.rs`) reuse, so the web
app can tell its own refusals from a sign-in proxy's `401` (#812). A `401`
without it is never Hatchdoor's.

Both attachment guards ask People and access for the agent behind the key on
every request and read the two switches from the current runtime snapshot, so a
cancelled key and MCP switched off count at once; a sign-in is independent of MCP state in
both. The upload guard accepts a key only while MCP *and* MCP writes
are enabled, so a write-mode disable revokes upload capability; whether the key may
change that Vault is the mutation core's to say. The asset-read
guard accepts it whenever MCP is enabled, so that `get_attachment`'s default
`download_url` is fetchable by the client that holds it (#176).

Admission on an agent key is **not** equivalent to a sign-in, and two
constraints carried by the read guard are what keep it from widening that
credential's reach. Over `/mcp` an MCP client reading attachment
bytes is bounded by `HATCHDOOR_MCP_MAX_BASE64_BYTES` and by #171's tool quota
and concurrency caps; the asset route's own bound is far larger (64 MiB) and it
sits outside the `/mcp` transport, so an unconstrained `download_url` would be a
way around both. Therefore an MCP-admitted request (a) spends the same quota and
concurrency budget as a tool call, against the *same* `RateLimiter` instance the
transport uses, obtained via `HatchdoorMcpTransport::limiter`, answering `429`
with `Retry-After` when exhausted, and (b) carries the `McpAssetRead` request
extension, which `vault_content.rs`'s asset handler reads to apply
`max_base64_bytes` as the response ceiling before the file is buffered. A
signed-in request carries no such extension and keeps the route's own bound.
The key is header-only on both, keeping it out of the request trace span.

`refuse_changes_from_other_sites` is layered over every route except `/mcp`
outside demo mode. It answers `403` to anything but `GET`, `HEAD` and `OPTIONS`
that another website asks for: `Sec-Fetch-Site` decides when it is sent
(`same-origin` and `none` pass), else `Origin`, which has to be the request's
own address or `HATCHDOOR_PUBLIC_URL`'s, read live. A request with neither
header passes and still needs a credential.

**Consumers:** `server.rs`, protected HTTP routes, `src/handlers/people.rs`,
`src/handlers/docs.rs`, and `mcp/auth.rs` (`presented_bearer`).

**Consumed dependencies:** People and access (`PeopleAccess::actor` and `vaults_of`, and
for a key `agent_behind` and `vaults_of_agent`), `arrival.rs`,
`handlers/people.rs` for who a request came from and the status of a refusal,
`people/refusals.rs` for its words, live
runtime configuration and `McpConfig` parsing for per-request attachment
authorization and for `HATCHDOOR_PUBLIC_URL`.

**Coordination paths:** `src/server.rs`, `src/config.rs`, frontend
`frontend/src/api/api.ts`, `scripts/dev-person.mjs`, and any route whose
authentication requirements change.

`RateLimiter::admit_tool_call` is the one admission sequence (concurrency,
then quota) for a tool call's worth of work outside `/mcp`, shared by the
asset-read guard and transfer-link downloads, and `too_many_requests` is their
shared `429`.
`redact_query_token` redacts a transfer link's `signature`, and the
`access_token` of an address kept from 2.x, and the `code` and `state` a sign-in service
puts behind `/auth/callback`, so none reaches the request
trace span (ADR-27). Transfer links are redeemed on their own routes, not
through these guards.

**Invariants:** a guard decides nothing about a person: it asks People and
access, which finds a sign-in and a key by fingerprint. No credential in a log, no credential
in an address other than a transfer link's.

**Validation:** `cargo test auth` and server/router tests.

### Transfer links

**Kind:** infrastructure/security.

**Owned paths:** `src/transfer_link.rs`.

**Public contract:** `TransferLinks` (one instance in `AppState`, built by
`with_clock` on the instance's clock), with
`mint_download`, `mint_upload`, `mint_note_replace`, `verify_download`,
`redeem_upload`, and `redeem_note_upload`; `MintedLink`, `Grant`,
`RedeemedLink`, `NoteUploadRule`, `LinkRefusal` (and its stable `code`s), `LINK_LIFETIME`,
`SIGNATURE_PARAM`, and `link_path`. A link is an absolute URL on the
Vault-scoped `/transfers/{*path}` route, its path spelled by `link_path`
(trimmed, `.` and empty segments dropped, because a client removes `.`
segments before sending; #586), whose query carries `expires`, `agent_key`, the ID
of the key that asked for it, which opens nothing (#1042), for uploads
`overwrite` and `nonce`, for a link that replaces a note
`expected_content_hash`, and a BLAKE3 keyed-hash `signature` over the Vault ID,
the relative path, the expiry, the key's ID, and the grant. A replacing note link is its own
grant (`Grant::ReplaceNote`), so an attachment link signs and parses exactly as
it did before ADR-32. `redeem_note_upload` answers `NoteUploadRule::Create` for
a plain non-overwriting upload link and `Replace` with the signed hash for a
replacing one, and refuses a plain overwriting link; `redeem_upload` refuses a
replacing note link. `verify_download` and both redemptions give back the key's ID, and
`handlers/transfer.rs` asks People and access what that key can do now, so a link stops
with its key and is refused like any other call on a Vault the key lost (ADR-59
decision 12). See ADR-27 and ADR-32.

Since #570 (ADR-49) `mint_upload` and `mint_note_replace` take the asking client's name, and both redemptions answer a `RedeemedLink` carrying the link's rule and that name. Since #598 both take an `UploadRequest`, the client's name and the `commit_summary` the minting call gave, and `RedeemedLink` carries the summary next to the name. Both are kept in memory by nonce until the link is redeemed or expires, and never enter the URL, the `Grant` or the signature. `None` means none was given or the link is no longer remembered.

**Consumers:** the MCP `get_attachment` and `create_upload_link` tools mint;
`src/handlers/transfer.rs` verifies and redeems, and compares an upload
form's named target through `link_path`; `src/auth.rs` redacts
`SIGNATURE_PARAM` from the request trace span.

**Consumed dependencies:** `Clock` for the moment a link expires,
`vault_read::encode_relative_path` for the per-segment path encoding.

**Coordination paths:** `src/app_state.rs` (the field), `src/lib.rs`,
`src/server.rs` (the `/transfers/{*path}` route and the span's `traced_uri`),
`src/handlers/mod.rs`, `src/mcp/tools/mod.rs` (`transfer_link_signer`), and
`src/config.rs` (`within_mcp_library_cap`, a filter beside the `EnvFilter`
that drops every event from the `rmcp` target tree below info whatever
`RUST_LOG` asks for, because a tool result can carry a link; a cap written as
`EnvFilter` directives is outranked by any directive naming a deeper module).

**Invariants:** a link names one Vault and one path and one direction and is
refused for anything else; it expires five minutes after minting, checked when
the transfer starts; the signing key is random and held only in memory,
so a restart strands every link; a link names the agent key behind it and the
signature covers that name, so nobody can point it at another key; a link is always
absolute, and minting is refused when there is no address to build it on;
no link credential reaches a log; an upload link is spent by its first
redemption; no link replaces a note without the expected content hash signed
into it at minting (ADR-32); this module never decides whether MCP or write
mode is on, nor what a key can do, which the redeeming adapter asks per request.

**Validation:** `cargo test transfer_link`, `cargo test transfer` in the server
router tests, followed by the full backend checks.

### Usage report

**Status:** Added by #477 (ADR-45), which builds and shows the report. #478
added the background job that sends it. #479 added the one-time sentence to
agents and the mark that it was spent.

**Kind:** infrastructure/background capability.

**Owned paths:** `src/usage_report.rs`.

**Public contract:** `USAGE_REPORT_SETTING` (`HATCHDOOR_USAGE_REPORT_ENABLED`,
off by default), `INSTALL_ID_PLACEHOLDER`, `UsageReport` (`new`, `reconcile`,
`install_id`, `observe_mcp_call`, `observe_web_request`, `save`,
`take_notice`, and an inert `Default`), `Build` (`current`), `current_report`, `UsageReportBody`, `status`
and the wire type `UsageReportStatus` (`enabled`, `install_id`, `report`, the
report as indented JSON text, and `last_sent_at`, the RFC 3339 time the
collector last accepted a report from this install ID, while the report is
on). The sending job (#478): `REPORT_INTERVAL` (24 hours), `RETRY_INTERVAL`
(one hour), `TICK_INTERVAL` (one minute), `ReportRequest` (`url`,
`user_agent`, `body`), `SendReport` (the seam that keeps tests off the
network), `collector` (the real request), `Reporter` (`new`, `tick`),
`UsageReport::last_sent_at` and `spawn`, which takes the demo-mode flag and
starts nothing when it is set. The outbound request is one `POST` of the
report as JSON to `https://telemetry-hatchdoor.battercloud.cc/v1/report` with
the user-agent `Hatchdoor`; a redirect is not followed and nothing in the
answer is used beyond success or failure. The report body is schema 1 of ADR-45:
`{"type":"event","payload":{"website","hostname":"hatchdoor","url":"/report","name":"report","id","data"}}`,
where `data` holds `schema`, `version`, `channel`, `os`, `arch`, `image`,
`search_model`, `vaults`, `notes`, `git_sync`, `mcp_enabled`, `mcp_writes`,
`mcp_active_7d`, `web_active_7d` and one `agent_*` yes or no per agent family,
and nothing else. The `usage_report` section of `state/instance.json`:
`install_id`, and the UTC day of the last MCP tool call (`mcp_seen`), the last
web request (`web_seen`) and each agent family last seen (`agents_seen`), plus
`last_sent`, the RFC 3339 time of the last report the collector accepted. The
agent families are a closed list matched on the name a client sends as
`clientInfo.name`; a new family, like a new field, is a new schema.
`take_notice(&VersionRecord)` (#479) says whether an opening MCP handshake
carries the one-time sentence about the report, and marks it delivered either
way in a section of its own, `usage_report_notice` (`{"delivered": true}`),
which the report's switch-off never clears.

**Consumers:** runtime composition builds the one `UsageReport` from a clone
of the shared instance state store, reconciles it at startup, holds it in
`AppState::usage_report` and feeds it web activity through
`record_web_activity`, and starts `spawn` with a `Reporter` on `collector`
beside the update check, aborting the task at shutdown;
`src/settings.rs` reconciles it after every
save and serves `status` as the settings response's `usage_report`;
`src/mcp/adapter.rs` feeds it each tool call's client name and asks
`take_notice` at each `initialize` and `server/discover`; the frontend
Settings page shows the report text, the install ID and the time of the last
report.

**Consumed dependencies:** Live configuration foundation (the setting, read
on every reconcile and every tick), the instance's `Clock`, `ureq` as already compiled in (ADR-39),
the collector endpoint (the maintainer's infrastructure, set up outside this
repository), Instance state (`InstanceStateStore`, `base_version`, and
`VersionRecord`, whose `fresh_install` tells `take_notice` an upgraded install
from a fresh one),
`config::{version_string, build_channel, install_image}` (a build is a release,
and its channel `stable`, only when the `VERSION` build argument names the
crate's own version, #504), the Vault collection registry (which
Vaults are enabled and their Git mode), the cache's
`SqliteCache::snapshot_note_count` (one row count per enabled Vault, never
its notes), model setup (the chosen model, and whether an external search
model is named, which the report calls `external`, ADR-57), and `getrandom`
for the install ID.

**Coordination paths:** `src/lib.rs`, `src/app_state.rs`, `src/server.rs`,
`src/runtime_config.rs` (the setting's default), `src/instance_state.rs`
(`remove_section`), `src/settings.rs`, `src/mcp/adapter.rs`,
`src/config.rs` and `Dockerfile` (the `HATCHDOOR_IMAGE` build argument,
which marks the published image while the engine is read at run time, #705, and
`VERSION`, compiled in as `HATCHDOOR_RELEASE_VERSION`, which marks a release,
#504),
`README.md` (the paragraph under Configuration that names the setting, which
`.env.example` leaves out on purpose, #479), the frontend Settings page and its `settings.css`,
`frontend/src/features/help/contextualLinks.ts`,
`docs/design/design-system.html` (the report block and its last-report
row), `src/docs_bundle.rs` and
`docs/user-vault/03 Reference/Usage report reference.md` (the page the field
test reads), and `scripts/check-docs-freshness.mjs` (the `usage-report`
surface).

**Invariants:** HTTPS uses system trust, including `SSL_CERT_FILE` on Linux.
No outbound request while the setting is off or in demo
mode, none is started after the setting goes off, and none goes to any
address but the declared one:
no setting, variable or flag changes it; at most one successful report in 24
hours per install ID, across restarts, and never more than one attempt a
minute, even when the state file cannot be written (the minute and the
retry's hour are each held a second short, `TIMER_SLACK`, so a tick the timer
woke a moment early is not skipped); a failed send is tried
again an hour later, logged at debug, and nothing is queued; nothing is sent
with an ID that could not be saved; the body sent is the report Settings
shows; the user-agent carries no version; tests use only local fixtures; while
the setting is off nothing is
written to the section, no ID exists, and the hooks keep nothing; turning the
setting off clears the whole section and turning it on again makes a new ID;
an ID that could not be saved is never shown or used, and a section that could
not be cleared is not read back by the process that failed to clear it; a demo instance keeps nothing, even with
the variable set; every value in the report is a fixed word, a yes or no, or a
bucket; the raw client name is never stored or reported; each fact is written
at most once a day; the report is never offered over MCP, and the settings
response that carries it is not served in demo mode; `take_notice` is true
at most once per install, only when the version record's `fresh_install` is
`None` and the setting is off and not pinned, never in demo mode, and at most
once per run even when the mark cannot be written. The manual page's field
table and the report's fields are the same set
(`the_manual_page_documents_exactly_the_fields_the_report_carries`).

**Validation:** `cargo test usage_report`, `cargo test outbound_https_trust` on Linux, `cargo test handlers::settings`,
`cargo test instance_state`, `cargo test mcp`,
`node scripts/check-docs-freshness.mjs --validate-table`, followed by the full
backend checks.

### Bundled manual

**Status:** Added by #421 (ADR-38).

**Kind:** product capability/domain core.

**Owned paths:** `src/docs_bundle.rs`.

**Public contract:** `pages()` (Home first, then path order), `home()`,
`page(name)`, and `search(query)`, which returns at most `SEARCH_RESULTS`
pages, private ones included; `manual()`, the `Manual` behind them, whose
`search(query, include_private)` can leave private pages, and links to them in
excerpts, out, and whose `markdown_linking(page, link)` renders a page with
each wikilink pointed wherever `link` says (or reduced to its text);
`ManualPage` (`name`, `title`, `markdown`, `private`) and `ManualSearchHit` (`page`, `excerpt`).
`private` is `private: true` in the page's frontmatter (ADR-38 decision 6).
`Manual::from_sources` builds a manual from fixture pages for tests. A page's name is its path under
`docs/user-vault` with each folder's ordering number dropped and every segment
put through the note slug rule, so `03 Reference/MCP tools reference.md` is
`reference/mcp-tools-reference`. `page` ignores case, surrounding slashes and a
`#heading` fragment. A page's `markdown` has no frontmatter, and every wikilink
outside code is a Markdown link to a page name, plus a `#heading` anchor in the
note slug rule when the link names a heading, or the `#^id` it was written
with when it names a block (#578), which the Help reader anchors. `search` is case-insensitive word
matching with a trailing plural `s` folded and common words such as `how` and
`the` dropped from the query. Pages rank by how many query words their title
holds, then their headings outside code, then how often the words appear
anywhere, code included; a query that matches nothing returns nothing. Ahead
of that order, a query word with punctuation between its letters or digits
(`find_text`, `docker-compose.yml`) is looked for exactly as typed, ignoring
case, in each page's title and Markdown, code included: pages holding more such
words rank first, and their excerpt is the first line outside code that shows
one, or the first code line when only code does (#522).

**Consumers:** the MCP `read_docs` and `search_docs` tools
(`src/mcp/tools/read.rs`), the public manual routes in
`src/handlers/docs.rs` (which the frontend Help reader reads), and
`src/handlers/whats_new.rs`, which reads the private What's new page's
releases.

**Consumed dependencies:** `vault::slugify` for page names and anchors,
`vault::wikilinks` for the links to rewrite, none of them in code (#1004), and
`cache::parse::{frontmatter_span, parse_fence_marker,
parse_frontmatter_metadata}` to strip frontmatter, read the `private` flag and
leave code blocks alone.

**Coordination paths:** `src/lib.rs`, `Dockerfile` and `.dockerignore` (the
image build must see `docs/user-vault` for `include_str!`), and
`scripts/check-docs-freshness.mjs` (the `bundled-manual` surface, and
`docs/user-vault/` as shipped content), and `scripts/check-mode.mjs`
(`MANUAL_RUST_TESTS` and `MANUAL_FRONTEND_TESTS`: the tests `just check`
runs when a branch only edits manual pages; its tests fail when a file that
names the manual is missing from them).

**Invariants:** every Markdown file under `docs/user-vault` is bundled and
nothing else is (`every_manual_page_is_bundled`, `only_markdown_is_bundled`);
every link on every page resolves to a bundled page and heading
(`every_link_on_every_page_resolves_to_a_bundled_page`); the manual is never a
Vault, a registry entry, a cache row or an embedding, so it never appears in
note search, the tree, stats, the graph or a Vault list; nothing writes to it;
it needs no Vault, index or model, so it answers during model setup.

**Validation:** `cargo test docs_bundle`, `cargo test mcp`, and
`docker build` for the image's view of `docs/user-vault`.

### Home folders and moving a Vault's folder

**Status:** Added by #1041 (ADR-60).

**Kind:** infrastructure/filesystem.

**Owned paths:**

- `src/home_folders.rs`
- `src/folder_move.rs`

**Public contract:** `HomeFolders::at_configured_path` reads `HATCHDOOR_PEOPLE_PATH`
(`PEOPLE_PATH`, by default `/data/people`) and refuses the start when a path the operator
chose overlaps the Vault mount, the state, the cache or the settings folder. When only the
default does, there is no people folder. `people_folder` answers `Ready`, `Missing`,
`TakenBy` the Vaults that are where it goes, or `Unknown` while the Vault list cannot be
read, asked of the disk each time. `setup_to_add` is the line or two an operator adds to
the setup file. `home` is the path of one home folder and makes it when it is not there,
`make_home` makes one for a new person, `free_place` picks the
folder of a new Vault in it, under ADR-44's rule for a name, and `make_folder` makes that.
`takes_a_home` says whether a folder is the people folder, holds it or is a home folder, which no Vault may be.

`folder_move::move_folder` moves a whole folder along a `Route` and gives back a
`MovedFolder`. Between two mounts it copies to `.hatchdoor-copying-<random>`, reads the copy
back, compares, and gives it its name. The caller then calls `let_go`, which refuses when the
original changed since and puts it aside as `.hatchdoor-moved-<random>`, and ends with
`finish`, which removes that, or `undo`. A `Route` can be written down first: `go_back`,
`is_copy_changed` and `clear_up` settle a move for a server that stopped in it, and delete
no copy that differs from the original. It knows the folder by when what is directly in it
last changed (ctime), which a rename leaves alone and a copy cannot have, or, for an empty
folder, by its own mtime. The inode comes after that: mergerfs and others give a renamed
folder a new one, and whatever stands in the old place the old one (#1073). When neither place is known to be the folder, `found` is an error
that names both, and nothing is deleted. `of_what_left` is for a caller that knows the folder
moved, as from an empty clone in its old place, and the record then says so. `delete_folder` deletes one. Both take
`keep_empty`, for a Vault that is the mount itself.

**Consumers:** People and access (`homes.rs`), Vault collection management
(`adding.rs`, `placing.rs`, `removed_and_given.rs`), Git synchronization (`folder_move`, for a clone it
sets aside), and `src/server.rs`, which builds `HomeFolders`.

**Consumed dependencies:** the Vault collection registry's `load` and
`canonical_or_normalized`, `folder_listing::{is_plain_name, same_name}`, and
`rename_flags` for a move that never replaces anything.

**Invariants:** Hatchdoor never makes the people folder. Nothing here decides who may ask.
A name is one plain folder name and never leads out of the home folder; a taken name is
refused and never merged. A symbolic link is moved as the link it is and never followed. A
move that fails leaves the original as it was.

**Coordination paths:** `src/lib.rs`, `src/server.rs`, `docker-compose.yml`,
`.env.example`, `justfile` (`.dev/people`) and `scripts/smoke-install.sh`, which checks
that a fresh install has a home folder.

**Validation:** `cargo test home_folders`, `cargo test folder_move`, `cargo test people`.

### Folder listing

**Kind:** product capability/adapter (the first filesystem read outside any
Vault, and since #494 the one write outside a Vault and instance state).

**Owned paths:** `src/folder_listing.rs`.

**Public contract:** `list_folders(root, relative, registry, limits)` returns a
`FolderListing` (`root`, `root_found`, `path`, `markdown`, `vault`, `folders`,
`skipped_invalid_names`) of the immediate subfolders of one folder under the
Vault mount, each a `FolderEntry` with its name, relative path, recursive
`MarkdownCount { count, at_least }`, the `RegisteredVault` rooted exactly
there, and `has_subfolders`; or a `FolderListingError` (`OutsideRoot`,
`NotFound`, `Unreadable`) with a stable `code`. `ListingLimits` defaults to
`MARKDOWN_COUNT_CAP` notes per folder and `COUNT_TIME_BUDGET` per listing. A
missing root is an empty listing with `root_found: false`, not an error.
`root` is the configured mount made absolute, not resolved through symlinks,
so a picker joins it with a folder's `path` to get the path a Vault is created
from (#430). See ADR-41.

`create_folder(root, parent, name, registry)` (#494, ADR-44) makes one new,
empty folder called `name` in the folder at `parent` and returns it as the
`FolderEntry` the listing would show (zero notes, no Vault, no subfolders); or
a `FolderCreateError` (`InvalidName`, `NameTaken`, `MountNotFound`,
`ParentNotFound`, `OutsideRoot`, `InsideVault`, `NotWritable`,
`VaultsUnknown`) with a stable
`code` and a plain `message` that carries no OS error text. It shares the
listing's root resolution, relative-path parsing, symlink-free walk and
hidden-name rule (`resolve_root`, `parse_relative`, `shown_folder`,
`is_hidden`), so a parent is exactly a folder the listing can show.

**Consumers:** `src/handlers/folders.rs` (`GET` and `POST /api/v1/folders`), and through
it Settings' `FolderPicker.tsx` in Add a Vault (#430), which the first-run
checklist (#419) reuses.

**Consumed dependencies:** the Vault collection registry's `load`,
`vault_path` and crate-private `ensure_outside_instance_state`.

**Coordination paths:** `src/lib.rs`, `src/app_state.rs`
(`vault_mount_root`), `src/server.rs` (the route with both methods, its
sign-in gate and demo refusal, and the field from `AppConfig::vault_source`),
`src/handlers/mod.rs`, `src/vault_registry.rs` (the widened check).

**Invariants:** the listing is read-only: it opens no file and writes nothing.
`create_folder` is the only write here and makes exactly one directory per
call, never a chain, and nothing inside it; never outside the mount; never
when the new folder would sit at or inside a registered Vault's root, a Vault
whose folder is missing included, and never while the registry cannot be
read (`VaultsUnknown`); never over an existing name; it deletes and
renames nothing (ADR-44). Both resolve the
configured root once and follow no symlink below it, so neither leaves the
root and the listing cannot loop; a requested path that is absolute or contains `..` is
refused; hidden folders, folders that would overlap instance state, and
non-UTF-8 names (counted) are left out; responses carry folder names and
counts only, never file names or content; it is not exposed over MCP; the
registry's containment rule is reused, not reimplemented.

**Validation:** `cargo test folder_listing`, `cargo test handlers::folders`,
`cargo test server::tests::folders`, followed by the full backend checks.

### HTTP wire types

**Kind:** shared contract.

**Owned paths:** `src/api_types.rs`.

**Public contract:** the shared serialized request and response structures
defined here, including resolve, recent, stats, and graph shapes.
Endpoint-local wire types remain owned by their handlers, notably write types
in `handlers/vault_write.rs` and diagnostics types in
`handlers/diagnostics.rs`. The legacy `RefreshResponse` is retired along with
the scope-less refresh surface; Vault-scoped refresh control remains
separately owned.

**Consumers:** `src/handlers/**` and the manually corresponding frontend types
in `frontend/src/types.ts` or feature-local client types.

**Coordination rule:** serialized field changes are interface changes. The work
packet must identify backend handlers, frontend consumers, and compatibility
expectations. Additive response fields are usually compatible but still require
the frontend contract to be checked.

**Validation:** affected backend handler tests, affected frontend consumer
tests, and frontend typecheck. Rust and TypeScript wire shapes are manually
synchronized; no automated cross-language schema check currently exists.

### Vault read model and filesystem interpretation

**Kind:** product capability/domain core.

**Owned paths:**

- `src/vault.rs`
- `src/vault/exclude.rs`
- `src/vault/index.rs`
- `src/vault/layers.rs`
- `src/vault/link_style.rs`
- `src/vault/links.rs`
- `src/vault/markdown_links.rs`
- `src/vault/note_file.rs`
- `src/vault/paths.rs`
- `src/vault/sections.rs`
- `src/vault/types.rs`
- `src/vault/wikilinks.rs`
- `src/vault/tests.rs`

**Public contract:** the intentional re-exports from `src/vault.rs`, notably
`VaultIndex`, note/tree/link types, path normalization helpers, layer and
exclusion types, `is_servable_asset`, and `split_wikilink_asset_body`. Nothing
here writes starter notes into a Vault (ADR-40). `VaultIndex`
additionally carries an asset index (`asset_paths`, `assets_by_name`) filled by
the same walk that collects the Markdown files, and `resolve_asset` reads it:
Obsidian's default link format writes an attachment embed as a bare filename and
resolves it by searching the vault, so a purely note-relative reading broke every
embed in a vault using one top-level attachments folder (#158). `is_servable_asset`
is shared with the read core's contained-resource seam
(`src/vault_read/assets.rs`), so resolution can never name a path the asset
route or the MCP `get_attachment` tool would refuse. Since #579 the servable
extensions include `canvas` (ADR-53), which puts every Obsidian canvas in
`asset_paths`: the write layer's canvas repair and the explorer tree's file
list both read it from there, so neither walks the Vault for canvases.
`resolve_note_link` answers a Markdown note link (ADR-28) through the same
path ladder (`resolve_path_ladder` in `paths.rs`, which `resolve_asset` now
calls too) over `note_paths`, the catalogue's notes keyed by path and by
filename. `resolve_asset` tries a target whole before it cuts a `#` or `?` suffix, for a
file with one in its name (#907). `resolve_asset_after` is `resolve_asset` over the catalogue as a
planned set of file moves (`AssetRelocation`) will leave it, for the write
layer (#874). `VaultIndex::link_resolution_catalog` builds only resolver lookups from published note identities, without touching disk, assets or graph edges. `unresolved_note_targets` in `links.rs` is the sibling pass used by link findings (#575): the graph's existing scanners skip code, attachment embeds are left out, an embed whose name reads as a note's counts (#848), and its resolvers identify missing or ambiguous wiki targets and missing Markdown note targets. Existing outgoing and backlink behavior is unchanged.
`markdown_links.rs` is the one scanner for Markdown links to notes: the link
graph reads it, and so does the write layer's rename and move
rewriting, through `rewrite_note_links`. The write layer's rewriting of links
to files takes the addresses to look at from `file_destinations`, a looser scan
of the same paragraphs (#1004), and reads one with `decode_destination` (#874).
`wikilinks.rs` is the one scanner for wikilinks and `![[...]]` embeds (#1004):
`wikilinks` gives each one outside code, which `markdown_links::code_in` finds,
spans a paragraph at a time. The link graph, both
rewriters of the write layer, the note download and the Bundled manual read it.
`rewrite_note_links` and the rewriting of links to files ask `DefinedLabels` whether the note defines a label before they write a
Markdown link behind a bracket (#997).
All of them read their lines from `cache::prose` (#970).
`link_style.rs` answers a Vault's link style (ADR-33) through
`vault_link_style`: `.obsidian/app.json` decides when it exists, read and
never written, and otherwise the Vault's existing links vote. The vote is
`count_link_forms` over the Vault's notes: `links::note_link_forms` counts one
note's wikilinks and `![[...]]` embeds against its Markdown note links and
local `![](...)` images, with the same readers the link graph uses, and a
process-wide memo keeps each note's counts until its size or modification
time changes, so a listing re-reads only changed notes. The scanner records
inline images as `MarkdownLink::Image` for that count only, and
`rewrite_note_links` leaves them alone.
`note_file.rs` is the one bounded reader of a Vault file (#636): `read_bounded` refuses anything but a regular file (a FIFO, a device, a symbolic link) without opening it for a blocking read, and refuses a file over the caller's bound before reading it. `read_note_text` is that read for a note's text under `MAX_NOTE_BYTES` (8 MiB, the MCP reply cap): `read_note_by_slug`, the read core's exact reads and attachment list, the link graph and `count_link_forms` read notes through it, `find_text` through `read_bounded` with the same bound, and the `app.json` probe under 64 KiB. The Index turn's note upsert reads through `read_note_text` too, so a note over the bound is listed without being read, under the `oversized` content-hash marker, with no text, chunks, links or tags, and one that became a FIFO or device after the scan loses its row in that turn (#670, #672). `read_open_bounded` is the same bounded read of a handle the caller opened itself: the write layer opens a note through its no-follow walk and reads it with it before an edit, so an edit of a note over `MAX_NOTE_BYTES` is refused as `invalid_write_input` without reading it whole (#670), and every later read of a note in the same write goes through it too (#672). `open_without_blocking` is the open those reads share, with no read attached: the write layer's attachment report opens through it and streams the whole file, since attachments have no bound (#736). `note_file_name` gives the file name of a note known only by its extension-free relative path, as a published snapshot row is, finding a `.MD` or `.Md` extension when no `.md` file is there (#637).
`sections.rs` is the one rule for what a Section is (#502), crate-private as `NoteSections`: `scan` finds every body ATX heading outside fenced or indented code (at most three leading spaces, no leading tab, one to six `#` characters and then whitespace), `span` gives the byte range from a heading's line to the next heading of the same or a higher level, and `heading_paths` gives each heading's path, its enclosing headings' text and its own joined with ` > `, passing over a heading with no text. The write layer, the read core's outline and section reads, and the chunker's heading paths share this scan and cannot disagree about a span or a path (#635). The crate-private `body_start` re-export locates the end of the canonical frontmatter block for section scanning and the read core's text-match place classification. `scan` skips that block automatically; `scan_from` starts at a caller-supplied line boundary for a caller that already has the same offset (#625).

**Consumed dependencies:** filesystem traversal and parsing; `cache::parse`
currently supplies content hashing to the index, the frontmatter parser
`parse_frontmatter_metadata` that `read_note_by_slug` fills `Note.metadata`
with (#521), and `cache::prose::content_lines` (#970) the lines the link readers
work on, with the ones that are code.

**Consumers:** cache population, handlers, MCP reads, write coordination,
watching, application startup, and chunking (`NoteSections` for heading paths, #635).

**Coordination paths:** `src/cache/**`, `src/vault_watcher.rs`,
`src/api_types.rs`, and adapters when a public vault type changes.

**Invariants:**

- Markdown files remain authoritative (ADR-01).
- Excluded/noise paths do not enter the index. `.git/` is built-in noise, re-includable with `!.git/` (#637).
- Layer markers remain visible to classification even under broad exclusions, except under `.git`, which the marker walk never enters (#637).
- An entry either walk may not open (`PermissionDenied`, or `NotFound` for one deleted mid-walk) costs only itself: the catalogue walk logs and skips it, the marker walk skips it at debug level (`paths::walk_error_costs_only_itself`, which the watcher's folder re-scan also uses, #674). An unreadable Vault root or any other error, such as a share's passing I/O fault, still fails the build, so the Index turn retries instead of unpublishing a folder's notes (#637).
- A note pattern in the exclude list covers its `.md` extension in any case (`ExcludeMatcher::is_excluded`); every other pattern matches case as written. Of two files differing only in the extension's case, the catalogue lists the `.md` one, and the write layer's `resolve_new_note_path` resolves a case variant to the existing file, so a create conflicts, an overwrite replaces it and a move refuses it (#637).
- A note path that is not UTF-8 is left out of the catalogue with a warning, and so is a layer marker in such a folder; nothing is listed under a shared fallback name (#637).
- `paths::is_note_path` is the one answer to "is this a note?": an `md` extension in any case. The catalogue walk, the write layer's `is_markdown_path`, note-path normalisation, note uploads and the startup note count all use it, and `strip_md_extension` strips the extension in any case to match (#247, #637).
- A note remains addressable while its layer is reported to callers.
- Every read the read model and the read core make of a note's or `app.json`'s bytes goes through `read_bounded`, so none can block on a FIFO or read without a size bound (#636).
- A note that is not UTF-8 fails `read_note_text` as `BoundedReadError::NotUtf8`. Every exact read reports it as `note_unreadable`, not retryable; the Index turn indexes its text lossily, so it stays in every listing and `find_text` matches it the same way (#637).
- `read_note_by_slug` fills `Note.metadata` from the file it just read, with the parser the frontmatter read uses, so an exact note read and `exact_note_frontmatter` agree. Frontmatter that does not parse leaves `metadata` as `None` and never fails the read, because reading the note is how it gets repaired (#521).
- A backslash before a wikilink's alias pipe is syntax rather than part of the
  target, so `[[Note\|alias]]` - the form a Markdown table cell forces - names
  the same note as `[[Note|alias]]` in the link graph and in wikilink
  resolution. `src/vault/paths.rs` is the single home for that split, shared
  with the write layer's rewriters, and no escape reaches
  `normalize_link_target`, which would read it as a path separator (#252).
- A Section's span has one implementation, `NoteSections::span`. Neither `replace_section` nor a section read computes it another way (#502).
- Wikilink resolution has one rule, `VaultIndex::resolve_wikilink_match`, which the link graph, the read core's resolve and resolve-batch reads and the write layer's rewriters all call (#626). The cache has no resolver of its own (#653). A target holding `/` matches a note's Vault-relative path in full or as a whole-segment suffix before any title fallback, and a leading `/` allows the full path alone; then the last segment matches a title with case folded; then its slug matches the slug a note's name folds to (`by_name_slug`), never a generated collision suffix such as `meeting-2`, so a link to a note that does not exist stays broken (ADR-28), and a folder the target names still ranks first there. Within a tier a full path beats a suffix, exact case beats folded case, the default surface beats a layer, and the note nearest the linking note's folder (the Vault root when there is none) wins; a remaining tie goes to path order and is reported as not unique. Titles, path keys, slugs and targets are compared NFC-normalised (`normalize_title`, `nfc_title`, `note_slug_base`), so a decomposed filename meets a composed link; the stored title and path keep their bytes.
- A note link is a wikilink or a Markdown link whose destination, once any
  `#anchor` is removed, ends `.md` in any case (ADR-28, #675), and both feed the same outgoing
  and backlink records. A Markdown target resolves by path from the linking
  note's folder, never by the wikilink title rule, and the two rules must not
  be merged. Links in code, image syntax and unused reference definitions do
  not count. A definition counts behind the marks of a quote, a callout or a
  list item (#970). `[1][x](Note.md)` is a link to the note unless the note defines
  `x`, a link inside another link's text is the one that counts, and a link or a
  definition can run over a line end (#997), so `markdown_links.rs` reads the
  definitions first and then a paragraph at a time. The web app takes its links
  from the page's parser (`noteTree.ts`); `markdownLinks.cases.json` beside it
  holds the cases both sides are tested against. The page leaves alone what it
  draws as text and the server still follows: a definition's line right under a
  paragraph, and a link in math or in HTML. `wikilinks.cases.json` holds both to
  the same wikilinks: code is what closes in the same paragraph or table cell, so
  a lone backtick hides nothing, and a `[[` begins a wikilink of its own (#1004).

**Validation:** `cargo test vault` and the full backend checks.

### Vault mutation

**Kind:** product capability/domain core; safety-critical.

**Owned paths:**

- `src/vault/write.rs`
- `src/vault/write/asset_reach.rs`
- `src/vault/write/assets.rs`
- `src/vault/write/attachments.rs`
- `src/vault/write/canvas.rs`
- `src/vault/write/frontmatter.rs`
- `src/vault/write/fs_ops.rs`
- `src/vault/write/intent.rs`
- `src/vault/write/notes.rs`
- `src/vault/write/paths.rs`
- `src/vault/write/rewrites.rs`
- `src/vault/write/tags.rs`
- `src/vault/write/types.rs`
- `src/vault/write/undo.rs`
- `src/vault/write/tests.rs`
- `src/vault/write/tests/asset_links.rs`
- `src/vault/write/tests/canvas.rs`
- `src/vault/write/tests/journaled.rs`
- `src/vault/write/tests/note_names.rs`
- `src/vault/write/tests/undo.rs`

**Public contract:** write functions and result/error types re-exported from
`src/vault.rs`, including note CRUD-by-move, section/edit primitives,
shallow frontmatter merge (`update_note_frontmatter`), attachment
operations, the Vault-wide tag rename (`rename_tag` with `TagRename`,
`TagRenameNote`, `TagRenameError`, and `UnsupportedTagNote`), the Vault-wide
tag delete (`delete_tag` with `TagDelete`, `TagDeleteNote`, `TagDeleteError`,
and `NestedTag`, #258), the path-addressed note checks a note upload makes
before its bytes arrive (`note_target` with `NoteTarget`,
`note_exists_conflict`, and `check_note_content_hash`, #303), allowed
attachment extensions, the crate-visible `normalize_note_relative_path` and
`normalize_attachment_relative_path` shared with the mutation core so exclusion
checks use the same separators and note extension as writes (#624),
`WriteOutcome`, `WriteError`, and `UnrewritableNote`,
which `WriteError::LinkRewriteUnsupported` carries (#360). `delete_note` returns
its outcome with a `DeleteUndo`, the opaque record `undo_delete_note` takes the
delete back from, and `RecentDeletes` holds the last twenty of those for one
Vault (#848, ADR-11). `undo_delete_note` also returns an `UndoneDelete` for
`RecentDeletes::mark_undone`, and `WriteOutcome` and `AttachmentOutcome` name
the files a write moved as `moved_files` (`MovedFile`), which the mutation core
hands to `RecentDeletes::follow_moves` after every write (#970).
`WriteError::UndoUnavailable` says a record's files are
gone from the trash or changed there. Since #631 every
multi-note write (`move_or_rename_note`, `archive_note`, `delete_note`,
`undo_delete_note`,
`move_attachment`, `rename_attachment`, `delete_attachment`, and the applying
`rename_tag` and `delete_tag`) takes the Vault's `IntentLog` as its last
argument, `None` only in tests, and the layer exports `IntentLog`,
`repair_interrupted_writes` and its `WriteRepair` report for Vault
activation (ADR-51).
`update_note_frontmatter` keeps an existing leading UTF-8 BOM at the start
when it creates, edits or removes the frontmatter block (#633).
`frontmatter.rs` is internal to the layer: `edit_frontmatter_block` is a plain
`pub(super)` function, deliberately not a trait or an extension point
(ADR-13), and its second caller is the Vault-wide tag rename and delete in
`tags.rs` (#242, #258).

**Consumed dependencies:** vault index/types, among them
`VaultIndex::resolve_asset_after` with `AssetRelocation` and `LinkForm`, the
read model's path and destination readers (`join_vault_path`, `relative_path`
and those of `markdown_links.rs`, #874), the local filesystem (and,
for the intent record, the `write-intents/` folder beside the Vault registry,
written with `serde_json`), the
filesystem rename-flag capability (`src/rename_flags.rs`) that decides whether
a commit can use `renameat2`'s flags here, the read model's bounded reader
(`read_open_bounded`, `MAX_NOTE_BYTES`, `BoundedReadError`) for every read of
a note's bytes (#670, #672), and `read_bounded` for the Vault-wide rewrite
planners, which skip a note over the bound as the link graph does (#670), and
`cache::parse` for content hashing, frontmatter span parsing, and the shared
Markdown code-region scanner (`cache::prose::content_lines`) that
keeps every link rewriter's idea of a code block identical to the indexer's. The
tag rename consumes `cache::parse::inline_tags`, the positional form of the
indexer's own inline-tag recognition, and `extract_tags` to read each rewritten
note back, plus `search::tag_matches` for what a tag and its namespace match. It
also consumes the vault read model's wikilink body splits
(`split_wikilink_note_body`, `split_wikilink_asset_body`), so a rewriter and
the link graph can never disagree about where a target ends (#252).
`replace_section` takes its headings and its span from the read model's `NoteSections` (#502); which heading the caller means, and the two refusals for a heading that is missing or not unique, stay in `write/notes.rs`. A missing heading is the typed `WriteError::HeadingNotFound` (#625), translated by the mutation core to non-retryable `heading_not_found` rather than generic invalid input.

**Consumers:** the Vault-qualified mutation core (`src/vault_mutation.rs`),
which since #186 is the sole caller of every write primitive. Three functions are
exceptions. The first is `list_note_attachments`, a read that lives here for its path
handling and is called by the MCP `list_note_attachments` tool through the
core's own `write_operation_error` translation. It takes the note's text from
the read core, which reads it under the read model's size bound (#636).
The second is `relink_note_files` (#908), a read called by the note download in
`src/handlers/downloads.rs`: it writes nothing and answers the note's text with
its file links repointed. The third is
`repair_interrupted_writes` (#631, ADR-51), which Vault activation in
`src/vault_runtime.rs` calls once per Vault per process, before the Vault
admits a write; that module also owns each Vault's `RecentDeletes` (#848). It moves and rewrites files outside the mutation core, so
what it changes reaches Git as an outside edit, without a write record.

**Coordination paths:** `src/vault_mutation.rs`, Git write records, frontend
write API/types, and configuration for archive or upload limits.

**Invariants:**

- All HTTP and MCP mutations use this shared layer (ADR-03).
- Optimistic concurrency uses the expected content hash.
- Every read the layer makes of a note's bytes goes through `fs_ops.rs`'s
  `read_note_bounded` or `read_file_at_no_follow`, which open without
  following a symbolic link and with `O_NONBLOCK`, and read through
  `read_open_bounded` under `MAX_NOTE_BYTES` (#672), so no write blocks on a
  FIFO or reads a huge file whole while it holds the Vault's mutation guard.
  What a read that hits the bound, finds bytes that are not UTF-8, or finds
  something other than a regular file (a symbolic link included) does depends
  on the read. The pre-edit check, the asset plan's read of the moving note
  and the moved note's re-read refuse the write as invalid input, undoing it
  where it had begun. The commit's read-back of the file it replaces reports a
  conflict for one over the bound or not UTF-8, since the expected hash came
  from a bounded UTF-8 read, and refuses a non-file as a non-file destination.
  The journal's rewrite apply and the move checks report a conflict, the tag
  rewrite's re-check reports its plan stale, and the intent log's replay
  lists the note as needing attention. One unbounded read remains, and it is
  not of a note: `intent.rs`'s read of the intent record, a file Hatchdoor
  writes in its own state folder. `attachments.rs`'s `size_and_hash` streams
  a whole attachment, since attachments have no size bound, but opens it
  without following a final symbolic link and with `O_NONBLOCK`, and refuses
  anything but a regular file as a conflict before reading it (#736). A
  move or rename that finds its attachment swapped for one at the report
  rolls back like any other failure after the move, and the attachment list
  passes over a reference to anything but a regular file.
- A conditional write commits by exchanging its temporary sidecar with the
  destination wherever the filesystem can do that, so past that exchange the
  outcome a caller is told depends on whether the undo put the old bytes back.
  Where the filesystem cannot, the commit falls back to check-then-rename and
  the exchange-specific outcomes below do not arise, because nothing is
  committed before the check (ADR-26). The fallback keeps every error code and
  message shape, and loses only atomicity against a writer outside Hatchdoor.
  Which path runs is decided by the rename-flag probe, never by a bare
  `EINVAL`. A move also takes the fallback where swapping a file with its
  reservation folder leaves a wrong folder listing, as on FAT, while saves
  there keep the swap (#911). An undo that succeeds reports the
  original failure; one that cannot run leaves the write committed and
  unverified, and reports `recovery_required` rather than a plain failure, so
  no caller is told a write did not land when it did. A `recovery_required`
  message reaches every API client word for word, so it names the note and its
  sidecar without the directories above them.
- A write that is refused or fails before its commit removes its sidecar, so
  nothing it prepared reaches Git (#630). A symlink or anything other than a
  regular file at the destination is refused as invalid input, not as a
  retryable conflict. A replaced file keeps its permission bits, without
  set-ID or sticky bits since the bytes are the caller's, and its owner where
  the process may set it, or else its group where the process belongs to it.
  It also keeps the old file's access ACL, and an owner or group it could
  not keep is named in that ACL with the rights the mode gave them, never
  with more than any entry had in effect, and never as an id the process's
  user namespace cannot see (#661). A filesystem without ACLs keeps only
  the mode. A new file is created asking for 0666, so the umask or the folder's default
  ACL decides. The walk to a write's folder opens each folder above it as a
  path handle, so it needs only permission to pass through them. `import_attachment` without `overwrite`
  commits as `create_note` does, refusing a file that appeared after its
  existence check.
- A write that names part of a note edits that part and leaves every other byte
  alone (ADR-22). `update_note_frontmatter` rewrites only the lines its named
  keys own, so key order, one-line versus block lists, indentation, quoting,
  comments, and blank lines survive untouched; a replaced value inherits the
  shape its author used, and a new key is appended with any list on one line.
  A named key that cannot be located and replaced unambiguously refuses the
  whole call by name. The edited block is then reparsed and compared against the
  intended merge before anything reaches disk, which is the backstop for a block
  the key scanner reads differently from a YAML parser, an indented top-level
  mapping being the example, and the one case where an unnamed key can refuse a
  call (#257). `append_note`, `edit_note` and `replace_section` never pass the
  note through the whole-content preparation step: only the caller's text is
  converted, to the note's majority line ending (CRLF against lone LF, LF on a
  tie, the rule `LineEnding::of` shares with the frontend's `detectLineEnding`
  in `frontend/src/lib/sourceMap.ts`, so the two change together), and each converted ending or added separating line break is reported
  in `quality_warnings` (#316). Whole-content writes
  (`create_note`, `update_note`) keep their line-ending and trailing-newline
  normalisation; ADR-22 constrains partial writes only.
- A tag rename is all or nothing (#242). It plans every edit first and writes
  only when `expected_plan_hash` equals the fingerprint of a plan made again
  under the same lock; the fingerprint is a hash of the edits and of the text
  they replace, never server state. A note it cannot edit in place refuses the
  whole plan: a frontmatter `tags` list the shared editor would restyle (the
  editor is first handed the list unchanged and must reproduce the block byte
  for byte), an inline tag split by a code span, an inline tag renamed into a
  name without a namespace, or any note whose rewritten text the indexer would
  not read back as exactly the promised tags. The writes go through
  `MutationJournal` one note at a time, and a failure restores every note
  already written. A process that dies part-way leaves the plan's record,
  which the Vault's next activation finishes (ADR-51).
- A tag delete (#258) shares the rename's handshake, frontmatter editor,
  read-back backstop and journal, with its own fingerprint. It removes one
  exact tag from frontmatter `tags` values and never edits a note body. It is
  refused as a whole while any note carries a tag nested under the target or
  carries the target inline, because tag search is hierarchical and reads
  bodies, and the delete promises that a search for the tag then finds
  nothing. A list it empties stays as `tags: []`: the key is kept and the
  block never stripped, unlike `update_note_frontmatter` deleting its last key.
- A multi-note write survives the process dying part-way (#631, ADR-51).
  `MutationJournal::begin` writes the whole plan, every move and every
  rewrite with its plan-time hash, its resulting hash and its text, to the
  Vault's `IntentLog` and syncs it before the first step; a plan that cannot
  be recorded is refused before anything changes. `finish` removes the
  record on success, and `rollback` removes it once the in-process undo has
  run, complete or not, because the caller has been told the outcome. A
  record still present at activation belongs to a dead process:
  `repair_interrupted_writes` leaves the Vault as it was when no step had
  landed (removing a move's reservation folder), and otherwise rolls every
  remaining step forward, never rewriting a note whose hash is neither the
  plan's base nor its result, which it names as needing attention instead,
  and rewriting no backlink while a planned move cannot be finished. A step
  that fails with an I/O error keeps the record for the next start. `begin`
  never replaces a record already there: the write is refused, and only a
  journal that wrote the record removes it. The repair then moves every
  `.<name>.hatchdoor-tmp-<32 hex>` file outside `.git` to
  `write-intents/<vault-id>.leftovers/`, since one can hold the only copy of
  an outside edit, and logs each action. A record from a newer schema, or
  one that cannot be read, is logged and left in place.
- A note path the file system finds too long, in one name or as a whole, is
  refused as invalid input in `resolve_new_note_path`, before a folder is
  created or a plan recorded (#878). The limit is the file system's own:
  `too_long` looks each new name up. FAT reports an over-long name only on
  creation, so there it counts UTF-16 units instead. An
  attachment path gets no such check. A temporary file carries at most the
  first 95 bytes of its destination's name, so it fits where names may have
  143 bytes or more, and a numbered name in the trash is cut to
  fit, unless its extension alone fills it.
- Delete is recoverable trash; archive is move-based (ADR-11). A delete plans
  no rewrite of a link to the note (#848): only references to an asset that
  goes to the trash with it change, and only those count in
  `rewritten_notes`, block the delete when a note is not UTF-8, or are
  recorded for its undo.
- An undo is one journaled write (#848). It checks the trashed note's hash,
  the trashed assets and every old path (the `.md` case twin and a parent
  that is no longer a folder included) before it creates a folder or records
  a plan, and overwrites nothing. A note still at the hash the delete wrote
  gets its exact earlier text, but for a link that would miss its file, which
  moved on or lost its name to another: `AssetReach::reconnect` writes that one to
  reach it. For the note that comes back, a file that is gone is named in
  `quality_warnings` (#970).
  `asset_reference_rewrite_plan` skips such a note. In any other note the plan
  changes only references that would lose their file, or show another of the
  same name, and a note that is not UTF-8 is left as it is and reported in
  `quality_warnings` instead of refusing.
  Each remembered delete holds the files its texts name (`HeldFile`), and
  `RecentDeletes::follow_moves` keeps their places current through every later
  write. `RecentDeletes::mark_undone` settles what two deletes had to do with
  each other, so with nothing moved in between, undoing them restores every note to
  the byte in any order.
  `DeleteUndo` holds Vault-relative paths taken from the delete itself, so no
  caller input reaches the filesystem.
- A rename, move or archive of a note or an attachment repairs the Vault's
  Obsidian canvases, the one non-Markdown file this layer rewrites (#579,
  ADR-53). `canvas_rewrite_plan` in `canvas.rs` reads each `.canvas` file the
  index catalogued (`VaultIndex::asset_paths`, so none in an excluded
  folder) under the note size bound and, for every `file` node of the
  top-level `nodes` list whose decoded value equals an operation move's old
  Vault-relative path, replaces the characters between that value's quotes
  with the new path, escaped as JSON. Every other byte is copied (ADR-22),
  and the edited text is parsed again and must equal the original document
  with those values replaced, or the canvas is skipped. The moves are the
  operation's own: the note or attachment and each asset travelling with a
  note. The rewrites are appended to the operation's one plan, so they are
  recorded, compared against the plan-time hash, undone with the rest and
  finished by a restart like a backlink (ADR-51); a canvas that itself moves
  is keyed to its destination. A canvas that is not valid UTF-8 JSON, is
  over the bound or fails that reparse never refuses the operation: it is
  left untouched and named, one over the bound or impossible to open always
  and any other when its text contains an old path, in `WriteOutcome::quality_warnings` for a
  note and `AttachmentOutcome::cleanup_warning` for an attachment, and in
  the log. A delete of a note or an attachment plans no canvas rewrite.
  `rewritten_notes` never counts a canvas; `affected_paths` names it.
- A rename or move changes only a wikilink that resolves, from its
  own note's folder, uniquely to the moved note; any other link, one that
  ties with a namesake included, is copied through byte for byte, unless the
  move would hand it to a different note: `VaultIndex::relocated` answers
  which note each link reaches afterwards, and a link that would change is
  pinned to its note's full path, `/`-anchored for a root-level note. A link
  retargeted to the moved note is checked the same way and takes the first
  of its bare title, the new full path and the `/`-anchored path that reaches
  it, a target that holds `#`, `^`, `|`, `[`, `]` or a control character never
  counting as one that does (`breaks_a_note_wikilink`, #982). When none reaches
  it, as for a note named `C# tips`, the wikilink becomes a Markdown link
  (`markdown_link`, shared with the file rewriter) with the alias or the note's
  name as its text and its heading or block kept. Right behind a bracket, where
  the note defines a label that would make the two a reference link, a space goes
  between them (`needs_space_before`, #997). An embed takes the note's slug
  instead, with a folder when the slug alone is not enough, and becomes a
  Markdown link only when neither reaches the note.
- A rewrite leaves the frontmatter block parsing (#982). `LinkPlace` says where a
  link stands. A whole quoted value takes a Markdown link, written so that YAML
  reads it back whole, also in place of a wikilink whose new path holds that
  value's quote. Anywhere else in a property the kind of value is not known, so a
  link there takes only a wikilink that every kind can hold: a note link falls
  back to the slug, and stays as written when the slug does not reach the note,
  as a file link does. A Markdown path in a property
  has its quotes and backslashes encoded (`encode_property_link_path`).
- A pin is a change like any other, so a non-UTF-8 note holding one
  refuses the operation as #360 describes. A
  retargeted link swaps its target alone and keeps the whitespace around it
  and everything after it (#626).
- A rewritten backlink keeps its shape, and a link that resolved before a
  move still resolves after it: a path-qualified link takes the new full path,
  and any target without a folder path, whether a title, a title whose
  punctuation drifted from the filename, or a slug, stays bare as the note's
  new title (#256). The bare form is used only while the new title names
  exactly one note, and falls back to the full path otherwise (#235). An escaped alias pipe is part of that form: the
  rewrite retargets `[[Old\|alias]]` and hands the escape back, so the table
  cell it protects stays valid Markdown (#252).
- Markdown note links are retargeted in the same pass as wikilinks, so one
  file gets one rewrite (ADR-28). A retargeted path keeps the author's form
  wherever that form still reaches the note after the move, checked against a
  relocated copy of the note-path catalogue: bare stays bare, `/`-anchored
  stays anchored, a path from the Vault root stays so, and a note-relative
  path is recomputed from the linking note's folder; otherwise the
  note-relative path, then the anchored one, is written. Only the path part
  changes, never the link text, anchor or title; a reference link changes
  through its definition line. The moving note's own Markdown links are
  repointed from its destination folder. A written path escapes only what would
  break the link: whitespace, control characters, `%`, `#`, `?`, `|`, brackets of
  every kind, parentheses, and the colon of a path that would read as an address
  (`encode_link_path`, which `encodeLinkPath` in the web app's `linkStyle.ts`
  mirrors).
- The note being renamed or moved is one more note holding links to the target,
  so its own body follows that same rule (#254). Its rewrite is keyed to the
  note's destination path, because the note has already moved by the time
  rewrites are applied, and it composes with the rewrite of its file references that
  targets the same path rather than replacing it. `rewritten_notes` still
  counts only the other notes, so a rename whose one stale link is the note's
  own reports zero. Delete leaves the trashed body's self-link as written.
- A note the link planners cannot read is skipped, never rewritten (#360).
  One that cannot be opened at all, a dangling `.md` symlink being the
  example, holds no link the index knows of, as `build_link_graph` skips it
  too. One that is not valid UTF-8 is planned over its lossy text: skipped
  when nothing in it would change, and otherwise the whole rename, move,
  archive, delete (for an asset reference) or attachment move is refused before anything is written,
  folders included, naming every such note under `link_rewrite_unsupported`.
  The tag rename and delete skip an unopenable note the same way.
- A file counts as named by a moving note when `referenced_assets` reads a plain
  path to it from the note's folder, or when the app shows or opens it from the
  note (`AssetReach::files_named_in`, #905): beside the note on disk, then
  through `VaultIndex::resolve_asset`, then, for a file the app does not
  display, by its path from the Vault root. In that second
  reading a Markdown link to anything but a PDF or a canvas counts from the note's folder
  alone (#907, #970), a plain wikilink only for a PDF or a canvas, and a file behind a symbolic link not at all, so only
  a plain path can refuse the move for leading out of the Vault.
- An asset travels with its note only from inside the note's own folder (#225);
  for a note at the Vault root, whose folder is the whole Vault, only when no
  other note references it in any link form (#701). An occupied destination
  refuses the whole write - except where that
  destination is the asset's own file, which is a move to nowhere rather than a
  collision: no move and no rewrite are planned for it, and `moved_assets`
  counts what actually moved (#238). One file gets one move however many ways
  the note spells it, and no two files of one plan get the same destination;
  a trashed asset keeps its Vault-relative path under `.hatchdoor-trash`, with
  a number added when that name is taken there (#873).
- Every file reference that reached a file before a write reaches it after, in
  the moving note and in every other one (#874). `AssetReach` in
  `asset_reach.rs` is the one place that decides it: it resolves a reference as
  the app does, through `VaultIndex::resolve_asset_after` and then from the
  note's folder, once over the Vault as it is and once with the operation's
  moves applied. A reference that still reaches its file stays byte for byte;
  another is written in the author's own form (bare, from the Vault root, with
  a leading `/`, relative) where that form reaches the file, and otherwise in
  the first that does. A bare name a moved file would capture is pinned to its
  own file, as #626 does for a note link. A trashed file the app displays is
  written from the note's folder, since the index leaves the trash out. A file
  it does not display, such as a video, also counts from the Vault root, in the
  trash too. A path no wikilink can carry, such as one with a `#`, is written as a
  Markdown link or image (`fits_a_wikilink`, #970), since a wikilink would lead
  nowhere. A Markdown link to anything but a PDF or a canvas that reached its file from
  the note's folder is held to that folder: the app does not look those up, and
  other readers take them from there (#907).
- The attachment list (`list_note_attachments`) and the note download
  (`relink_note_files`) find a file through `AssetReach` too (#908): by
  `VaultIndex::resolve_asset`, then from the note's own folder, then, for a
  file the app does not display, from the Vault root. A Markdown link
  or a plain wikilink to anything but a PDF or a
  canvas counts from that folder alone, and the download leaves such a
  wikilink out. A rewrite writes a Markdown path encoded, since a plain space
  or parenthesis would end the link (#873).
- A refused rename, move, archive or delete names paths inside the Vault.
  `without_vault_folder` takes the Vault's own folder out of the quoted paths
  the move and write primitives report, in the journal's `rollback`, so a
  primitive quotes every path it names; the hash check before it names the
  note (#873).
- Paths remain within the canonical vault root.
- The upload allowlist is ingest policy only. `import_attachment` and the HTTP
  upload route apply it; `move_attachment`, `rename_attachment` and
  `delete_attachment` do not, because they act on bytes the Vault already
  stores (#247). What those three refuse instead is a Markdown target, which
  belongs to the note tools, and anything under `.git`, which is the Vault's
  own repository rather than content. Any non-Markdown file with an extension
  counts as an asset reference for listing and for note-move travel; an
  extension is still required, since that is what separates a file from a
  wikilink to a note, and the existing existence check is what keeps a dotted
  note title out of the plan.
- What the Vault excludes as noise is not an attachment either, and since #247
  `reject_noise_write` is applied to an attachment operation's source as well
  as its destination. The upload allowlist was the only thing keeping these
  tools out of `.obsidian/`; that protection now comes from the policy the
  Vault already states.
- Layer marker and excluded/noise writes remain protected at adapter and domain
  boundaries as applicable.
- Concurrent writes to one Vault are serialized through
  `VaultControlBlock::acquire_mutation`, a genuine per-Vault lock and the only
  vault write lock there is — the instance-wide `AppState::vault_write_lock`
  went with the legacy Git-sync task (#185). Since #186 that lock is taken in
  exactly one place, `src/vault_mutation.rs`, on behalf of both surfaces; the
  known gap #103 opened is closed.

**Validation:** `cargo test vault::write`, `cargo test vault_mutation`, and
the full backend checks. `cargo test canvas` runs the canvas editor's cases
and the canvas cases of every write.

### Vault-qualified read projections

**Kind:** product capability/domain core.

**Owned paths:** `src/vault_read.rs`, `src/vault_read/assets.rs`, `src/vault_read/query.rs`, `src/vault_read/saved_query.rs`, `src/vault_read/sections.rs`, `src/vault_read/text_match.rs`, `src/vault_read/link_findings.rs`.

`VaultReadCore::find_link_problems` (#575) lists one Vault's broken or ambiguous note targets, orphans or dead ends under the shared freshness envelope. `LinkFindingKind`, `LinkFinding` and `LinkFindingsResponse` carry findings, `total` and an offset `next_cursor`, never a score or repair state. Paging defaults to 50 and caps at 200. Malformed cursors are non-retryable `invalid_link_findings_cursor`. The broken-link pass uses the published note bodies and a resolution-only catalogue rebuilt from that same snapshot's identities, so sources and targets cannot come from different generations. It uses the graph's scanners and resolvers without changing graph edges. Orphans share the statistics computation, and dead ends have no resolved outgoing links. Browse-surface restrictions apply before any finding is computed; all readable layers participate.

**Public contract:** `VaultReadCore`, `BrowseSurface`, `AssetSurface`,
`NoteDownload` (#342), explicit `VaultScope`,
the common `VaultReadProjection` envelope, participant state/error types, and
Vault-qualified exact-note, tree, statistics, graph, and recent-note
projections, plus `VaultReadCore::saved_queries` and its wire types
(`SavedQueriesResponse`, `SavedQueryResult`, `SavedQueryOutcome`,
`SavedQueryTable`, `SavedQueryColumn`, `SavedQueryRow`, `SavedQueryTruncation`,
`SavedQueryTruncationReason`), and `VaultReadCore::saved_query` with its
wire types (`SavedQueryEvaluation`, `SavedQueryRows`), and `VaultReadCore::find_text` with its request and wire types (`TextMatchRequest`, `TextMatchResponse`, `TextMatchNote`, `TextMatchPlaces`, `TextMatchSnippet`, `TextMatchPlace`, `TextMatchUnread`, `TextMatchUnreadReason`; #500, ADR-46), and `VaultReadCore::note_outline` and `note_sections` with their wire types (`NoteOutline`, `OutlineHeading`, `NoteSectionsResponse`, `NoteSectionEntry`, `NoteSection`, `NoteSectionMiss`, `NoteSectionError`, `NoteSectionErrorCode`; #502). `VaultQualifiedNote`
carries `saved_queries: Vec<SavedQuerySummary>` (#277). `BrowseSurface` names which layer surface a caller may read.
`Everything` is the established behavior and stays the default: a layer demotes
a Note from the default *search* surface only, and an operator still reaches it
by slug, in the explorer, and on the graph, as do a demo's visitors who look
around as somebody (#1052). `DefaultOnly` is the clamp of a demo with nobody
picked (#109), selected through `BrowseSurface::of` and applied by both
`VaultReadCore::on_surface` and `search::vault_scoped::VaultSearchCore::on_surface`:
such a demo has no operator and no layer toggle, so a demoted Note is withheld from
exact reads, links, resolve, and download (as an ordinary not-found, so
withheld is indistinguishable from absent), and `BrowseSurface::restrict` drops
its rows from a published snapshot before any projection reads it, covering
tree, graph, recent, statistics, query, and a surviving search hit's outbound
links. A
link is dropped when either endpoint is withheld, since a surviving edge would
name the hidden Note. `BrowseSurface::layer_selection` parses the caller's raw
comma-separated layer tokens and clamps a restricted surface's selection to the
default surface, so the `layers=` query is not an escape hatch; it and
`VaultScope::parse` are the one implementation both adapters use, together with
the `clamp_recent_limit`/`clamp_search_limit`/`clamp_search_per_note_cap`
bounds and the shared `note_not_found` failure (#188). The one bound that
differs by adapter is the recent list's: `web_recent_limit` has no maximum,
because Home grows its list to every Note in scope, while the MCP tool keeps
`clamp_recent_limit`'s 25. `recent_notes` is `recently_modified` with the
total beside it, and the MCP result does not carry that total (#850). `statistics_detail` (#137) is the exact-read counterpart to the
lean collection `statistics` projection: it returns `VaultQualifiedStats`
directly (never wrapped in `VaultReadProjection`, like `exact_note`), scoped
to exactly one Vault via `collection`'s `VaultScope::One` gating, computing
every legacy `VaultStatsResponse` field from the same published snapshot
`statistics`/`trees`/`graphs` read rather than the single-Vault-shaped SQL
cache tables the retired scope-less statistics query read. Its
`activity_by_month` is a window rather than a list of findings (#298): exactly
six `MonthActivity` entries, oldest first, one per calendar month ending at the
current UTC month, zero-filled where no Note was created, and counting no Note
from outside the window. Each entry's `created_count` counts Notes by created
date (#300, ADR-29): a `created` property that reads as a date, else, for a
Git-backed Vault, the commit that first added the Note through the Vault's
`NoteHistory` (`git/note_history.rs`, held on its control block), looked up
by the Note's file name with its extension spelled as on disk (#675), else
modification time. `created_date_status` reports `estimated` when history
should have dated a Note and could not (shallow, unreadable) and `reading`
while the walk is still running; the recent lists stay on modification
time. `VaultScope`
serializes as the flat scalar
`docs/migrations/vault-scoped-clients.md`'s envelope documents — the Vault
ID's canonical text for `One`, or the literal `"all"` — mirroring exactly what
a caller passes as the `scope` path segment, rather than serde's derived
externally-tagged shape. `resolve_wikilinks` resolves every target in a batch
against one
catalog build, rather than one build per target. `resolve_batch`
generalizes it to note *and* asset targets over that same one build (#158),
taking the embedding note's Vault-relative directory because an asset target
resolves relative to the note that names it, and a wikilink target's tie
between namesakes goes to the one nearest it (#626); assets are returned as
Vault-relative paths, since an asset has no slug. Resolution does not apply
the browse surface: an embed only resolves for a caller already reading the
note that contains it. Fetching the resolved asset does, through
`asset_on_surface`, so on a demo with nobody picked an embed pointing under a demoted directory
resolves but its fetch is refused (#154). `vault_directory`
resolves one Vault's local Markdown directory under the same
not-found/disabled/unavailable gating as exact reads (reusing
`VaultControlBlock::ensure_accepting_operations`, widened to `pub(crate)`,
rather than re-deriving that check), without building a full index, for
adapters that only need the path (contained asset/attachment/download
serving); it additionally confirms the directory exists on disk, since a
managed-Git Vault can be enabled and accepting operations before its checkout
has materialized, and reports that as the same retryable
`vault_read_unavailable` code an exact-note read's index build would rather
than a caller discovering an unrelated raw filesystem error later.
`asset_on_surface` applies the complete demo-readable policy to a contained
asset's Vault-relative path: it must occur in the Vault's asset catalog
(which has already applied configured and built-in noise exclusions) and
survive `BrowseSurface` layer selection. The catalog is the `IndexedAssets`
the Vault's latest Index turn kept on its control block (#377), so a demo
answers a page of embeds without walking the Vault per image, and a file
added, removed or moved under a layer marker changes the answer when the
turn after it lands; before a Vault's first turn has scanned, a one-off
`authoritative_catalog` build answers instead. A file gone from disk is still
refused by `contained_asset`'s own containment and regular-file checks. A demo with nobody picked therefore cannot bypass
its default-only Note surface by requesting a demoted, noise, or excluded asset
directly; ordinary `Everything` reads retain the legacy contained-asset
behavior. `AssetSurface` is that same decision captured from one index, for a
caller checking many paths: `asset_on_surface` delegates to it, and the note
download carries one (#342) so a demo zip never holds an asset the asset route
refuses.
`query_notes` (#274) selects the Notes whose tags, path, and frontmatter
properties satisfy every stated condition, restoring the capability the
multi-Vault rewrite retired. It selects rather than ranks, and nothing in
`src/vault_read/query.rs` reaches the retrieval path: conditions are tested
against the published snapshot's structural rows, so a Vault whose generation
carries no vectors answers in full and there is no score to order by. The
condition vocabulary is `NoteQueryCondition` — a tag (nested-aware), a
Vault-relative `path_prefix` (segment-aware and case-insensitive), or a
property tested by one `PropertyOperator` — and the `NoteQueryResponse` rows are
Vault-qualified, projected with the properties the caller named, ordered by
path then Vault then slug, and flagged `truncated` when the clamped `limit`
held Notes back. `CompiledQuery::compile` validates the whole query before any
Vault is resolved, so a malformed one is the `invalid_query` refusal at every
scope; the two shared tag primitives it normalises and matches with,
`search::normalize_tag_path` and `search::tag_matches`, live in the shared
search vocabulary so a query and the `#tag` search shorthand cannot disagree
about what a nested tag is. The `limit` is clamped inside `compile` rather than by each adapter, so a
caller cannot reach the core with a zero limit and be told its complete answer
was truncated.
`saved_queries` (#275, ADR-21) evaluates every saved query in one Note: each
fenced `base` block in its authoritative Markdown, optionally named by a
`<!-- hatchdoor-query: name -->` marker separated from it by blank lines only.
`src/vault_read/saved_query.rs` parses a documented subset of the Obsidian
Bases syntax and compiles its filters into the same private
`query::CompiledCondition` tree `query_notes` evaluates, which gained `All`,
`Any` and `Not` combinators and a `Subject` (a property, or the file's name,
basename, path or folder) for exactly that purpose, so there is one condition
engine, not two. A construct outside the subset that could change which rows
appear refuses that saved query with a `SavedQueryRefusal` carrying the
construct and a sentence naming it, rather than being partly applied; a
presentation-only one (`groupBy`, `summaries`, a view type other than `table`)
is set aside into the outcome's `ignored` list and every row is still drawn
(#276). The rows come from the Vault's published
snapshot, inside the usual projection envelope, and are never written anywhere:
a result is recomputed on every call, so a filter against `now()` answers
afresh with no file change, and search, backlinks, statistics and the graph
never see it. The Vault is the Note's own and there is no scope argument.
Rows are ordered by title, then path and slug, and held to
`SavedQueryCeiling::ENFORCED` (notes scanned, rows returned) as well as the
view's own `limit`. The scan ceiling is one budget for the whole Note, spent by
each evaluated query, so repeating a block cannot multiply the work of one read;
a query past it answers `stopped` rather than a partial table, and a Note holds
at most `MAX_SAVED_QUERIES_PER_NOTE`. `SavedQueryOutcome` has separate
`populated`, `empty`, `refused` and `stopped` variants, and only
`SavedQueryOutcome::evaluated` builds the first two, choosing `empty` exactly
when no row qualified, so zero rows never arrive without a state saying why.
Marker problems belong to the Note, not to one query, so they are reported
beside the results in `SavedQueriesResponse::marker_problems`: a marker with no
`base` block after it (`orphaned`, with its file line), a name that is not a
slug (`unusable_name`; that block is unnamed), and a name claimed by several
blocks (`duplicate_name`; each keeps the name it claims, and the report is what
tells an addresser it names none of them). None changes a row. Two strings that both read as a date
or date-time compare as instants in the shared `compare`, which `query_notes`
uses too, so `now()` orders correctly against `2026-09-18 10:00` or a zoned
timestamp; any other pair compares byte-wise as before. `now()`, `today()` and
a zoned value are all read in the zone `TZ` names, UTC when it is unset, through
the one `operator_wall_clock` in `query.rs` (#584). A folder condition
(`file.inFolder`, and `path_prefix` in `query_notes` and `find_text`) selects
Notes inside the folder only, never a Note whose path equals the folder.
`saved_query` (#277) addresses one saved query in a Note by its marker name and
evaluates only that one, with the whole scan budget, against the Note's own
Vault. The name may be omitted only when the Note holds exactly one. Selection
never falls back to position, so reordering a Note cannot change what a name
answers, and each way a request misses is its own `VaultReadError` code, all
listed in `public_code` and none retryable: `no_saved_queries`,
`saved_query_name_required` (the message lists the names),
`saved_query_not_found`, `saved_query_name_ambiguous` (the `duplicate_name`
collision), and, from the evaluation itself, `saved_query_refused` (naming the
construct) and `saved_query_stopped`. Only `populated` and `empty` reach
`SavedQueryRows`, so a refused or stopped definition cannot arrive as rows.
`VaultQualifiedNote::new`, used by every exact Note read, fills
`saved_queries` with the Note's saved queries by the name each may be addressed
by, `null` for none or an unusable one, parsed from the Markdown and never
evaluated, so both the HTTP note read and `get_note` report them while
`note.content` stays the authoritative file (ADR-21 part 4).
`VaultReadProjection::map` / `try_map` and the private `one_vault` carry an
envelope's freshness onto a single-Vault datum.
`exact_note_frontmatter` and `note_attachments` are the surface-gated
counterparts of the frontmatter and attachment-listing reads the MCP tools used
to answer from a raw index build of their own (#188); both return `Ok(None)`
for a Note this surface withholds, indistinguishable from an absent one.
`VaultNoteFrontmatter` carries `content_hash` (#227), computed by
`cache::parse::content_hash` — the one canonical helper every write receipt and
every `expected_content_hash` comparison uses — over the content the
frontmatter read has already loaded. It is therefore identical to the hash
`exact_note` reports for that Note at that instant and costs no extra
filesystem read, and it is not optional: the hash covers the whole file, so a
Note with no frontmatter block still has one to report.
`note_outline` and `note_sections` (#502) are the partial reads of one Note, in `src/vault_read/sections.rs`. Both are exact reads like `exact_note_frontmatter`: the catalog walk, the browse surface (`Ok(None)` for a Note this surface withholds), one read of the Note's file through the shared private `visible_note_file`, and the canonical `content_hash` of the whole file. Neither is wrapped in `VaultReadProjection`. The outline reports the file's size, the frontmatter block's size (delimiter lines included, from the read model's crate-private `body_start`), the size of the text before the first heading, and every body heading with its text, level, heading path and Section size; the frontmatter size, the opening text and the Sections of the headings under no other heading sum to the file's size. `note_sections` takes 1 to `MAX_SECTION_HEADINGS` (10, public so the MCP schema can state it) strings and answers one `NoteSectionEntry` per string, in order: a string that is the text of exactly one heading selects it, and otherwise it is compared with each heading's path and must equal exactly one. Requests are trimmed and otherwise matched exactly. A miss is data in its own entry (`heading_not_found`, or `heading_ambiguous` with the matching paths), so the other entries still answer; only a malformed list refuses the call, as `invalid_heading_selection`, before any Vault is resolved. The Section text travels in a field named `section`, never `content`, so a partial read cannot be mistaken for the whole Note an `update_note` replaces. Headings and spans come from the read model's `NoteSections`, scanned from the end of the frontmatter block, so a `# comment` in the YAML is not a heading here. `replace_section` now skips the same frontmatter block, so YAML comments and fence markers cannot change its selection or span. Both also ignore headings and fence markers indented by four or more spaces or a leading tab (#625). Every search hit's `heading_path` is the path of one of these headings, because the chunker takes its headings from the same `NoteSections` scan (#635). An ambiguous request lists every heading it matched by text or by path.

`exact_note` returns the `Note` the Vault index read, with `metadata` filled from the file's frontmatter by the same parser `exact_note_frontmatter` calls, so the two reads agree on tags, aliases and properties (#521). The two differ only on frontmatter that does not parse: `exact_note` still answers, with `metadata: None`, and `exact_note_frontmatter` refuses with `invalid_frontmatter`.
`vault_capabilities` reports one Vault's own mutation/sync posture under the
same gate, for an adapter describing a Vault rather than reading it.
`contained_asset` is the single home for the contained-resource policy both
surfaces answer on: the Vault gate, path containment against the canonical
root, the servable-extension allow-list, the content-type table, the response
bound, and `asset_on_surface`. Its primitives stay private to
`src/vault_read/assets.rs`; adapters see only `ResolvedAsset`,
`AssetPathError` (which owns each outcome's stable `code` and message, while
the HTTP status stays in `handlers/assets.rs`), `AssetReadError`, and
`encode_relative_path`. `VaultResolveResponse` is the wikilink-resolution
projection, relocated here from `handlers/vault_content.rs` in #188 so both
adapters serialize the same type. `VaultReads` is the owned handle that runs a
read off the async runtime (`OffloadedReadError` separates the Vault's own
structured failure from a blocking task that never completed), so neither
adapter re-implements the clone-and-`spawn_blocking` prologue — MCP had drifted
into running index builds and filesystem reads straight on a tokio worker.
`VaultReadError::public_code`/`into_operation_error` give one translation from
the core's internal spellings to the stable `{code, message, vault_id?,
retryable}` object both surfaces report.
`trees` takes a `TreeScope` alongside the Vault scope (#192): the folder it
starts from, how far below it descends, and whether Notes appear at all, with
`TreeScope::default()` the whole Vault every caller read before. The narrowing
lives here rather than in an adapter, so the HTTP route — which passes the
default and always will, since the explorer draws the entire tree — and
`get_tree` share one implementation. A folder the Vault does not have is the
non-retryable `folder_not_found`, never an empty tree, so a mistyped name and
an empty folder stay distinguishable; under `all` it lands on the participant,
the same route any other non-participation takes, which is why `collection`'s
per-Vault projection is fallible — and `trees` raises it back to a refusal when
no Vault produced a tree, so the blur does not simply move up to the collection.
`TreeScope::include_files` (#579, ADR-53) adds `files` to each folder: one
`VaultExplorerFile` (`name`, `relative_path`) per `.canvas` path in the
Vault's `IndexedAssets`, withheld under a layer the browse surface hides and
empty before the Vault's first Index turn. Only the HTTP tree route sets it.
`files` is left out of a payload where it is empty and out of the
`JsonSchema`, so `get_tree`'s reply and `outputSchema` are unchanged. A
folder holding only a canvas is a folder of that tree. The content-type table
answers `application/json` for a canvas.
Zero enabled Vaults stays the empty projection it has always been. `VaultExplorerFolder` reports `note_count`
(the Notes directly inside it) and marks `truncated` when `max_depth` held it
back; `VaultExplorerNote` carries no `vault_id`, because the `VaultTree` around
it already does. Flat projections that mix Vaults in one list —
`VaultRecentNote`, search hits — keep theirs.
`exact_note_for_download` returns a `NoteDownload`: a Note, its containing
directory, the index it was found in, and the Vault's `AssetSurface`, from one Vault control-block fetch
and one index build. That is required whenever a caller
needs both, since a concurrent Vault edit reconciles a *replacement* control
block rather than mutating the current one in place, so two independent
`exact_note`/`vault_directory` calls could otherwise observe different Vault
generations. Every content read (`control_and_catalog`, `exact_note_links`,
`vault_directory`, the demo asset check) goes through the private
`readable_control_block`, which refuses a Vault whose activation is not
`Active` with retryable `vault_read_unavailable`, and `selected_vaults` marks
such a Vault `inactive`, so `try_collection` and `search::vault_scoped` report
it as an unavailable participant without reading its retained snapshot
(#641). The private `control_and_catalog` seam shares the
control-block-then-catalog-build sequence between `catalog` and
`exact_note_for_download` so the two cannot diverge on identical failure
conditions.
Every exact read except `exact_note_links` builds only the Vault's catalog
(`VaultControlBlock::authoritative_catalog`), which walks paths and reads no
note's content (#361): a note read, a frontmatter read, wikilink resolution
(single and batch), attachment listing, download and the demo asset check
cost one directory walk plus the requested Note's own file (the demo asset
check costs none once the Vault has been indexed, #377). The Note's
content and `content_hash` are read from disk on every call and never
cached. `exact_note_links` alone needs the link graph and takes it from
`VaultControlBlock::linked_index`, which reuses the graph until the Vault
reports a change (see Runtime composition). The browse surface is applied
after the graph is fetched, so one kept graph serves both surfaces.

**Consumed dependencies:** the Vault runtime's authoritative per-Vault catalog
and kept link graph,
the shared cache's published Vault snapshot seam, existing Vault note/link
types, and Runtime Search's two tag primitives (`normalize_tag_path`,
`tag_matches`) for a query's tag condition. That last one is a dependency on
the shared search *vocabulary*, not on retrieval: nothing here calls
`VaultSearchCore`. `find_text` reads each Note's file from the Vault's directory and takes the frontmatter block's extent from `cache::parse::frontmatter_span`. The outline and section reads take that same extent, and their headings and spans from the Vault read model's `NoteSections` (#502). `statistics_detail` also reads a Git-backed Vault's
`git::NoteHistory` through its control block to date notes (#300).

**Consumers:** `handlers/vault_content.rs` (exact note/link/resolve reads,
`saved_queries`,
`vault_directory`, and the contained-asset route),
`handlers/vault_collection_reads.rs` (the collection-read projections `trees`,
`statistics`, `graphs`, `recently_modified`), and — since #188 — `mcp/tools/read.rs`
for every one of the Vault read tools (`mcp::tools::READ_OPS`). All three are thin adapters with
no read domain logic of their own. The core has no adapter or route ownership.

**Coordination paths:** `src/cache/vault_snapshots.rs` for read-only
Vault-qualified snapshot rows, `src/cache/mod.rs` for the crate-private seam,
`src/vault_runtime.rs` for the authoritative exact-read catalog, the kept
link graph, and the Index turn's retained `IndexedAssets`.

**Invariants:**

- Exact reads inspect the requested Vault's Markdown directory; SQLite remains
  a disposable projection (ADR-01).
- A Note over `MAX_NOTE_BYTES` is refused on every exact read with `note_too_large` (HTTP 413) before its bytes are read, and `find_text` lists it as `unreadable`; a Note path that is no longer a regular file is `note_unreadable` and `unreadable`. `find_text` adds no reason for size, since a client checks replies against the `outputSchema` it connected with (#636).
- Note content and its hash are never older than disk. Links and backlinks
  are the one exception the maintainer accepted (#361): after an edit made
  outside Hatchdoor they may lag disk until the watcher reports the change,
  at most `WATCH_MAX_DEBOUNCE` after the burst began. A Hatchdoor write never
  lags, and a Vault with no running watcher never serves a kept graph. An
  edit inotify never sees (another host writing to a network mount, a
  Windows folder under Docker Desktop, a subdirectory past
  `max_user_watches`) is reported by the watcher's folder re-scan instead,
  so there the lag is at most `RESCAN_INTERVAL` (ADR-43), the same bound
  search indexing has.
- Every selected or returned note identity includes an immutable Vault ID; no
  default or sole-Vault inference exists.
- One-Vault snapshots are explicit about stale availability, unavailable
  snapshots never become empty data, and all-Vault reads preserve participant
  status and Vault grouping.
- A Vault whose generation carries no vectors reads as
  `VaultParticipantState::NotSearchable` in semantic search only; browsing,
  keyword and tag reads use the same structural rows and report `Fresh`. It is
  never reported `Unavailable`, which would claim its Notes are missing rather
  than merely unembedded.
- Trees, statistics, and graphs remain grouped by Vault; graph edges never
  cross a Vault boundary.
- A narrowed tree read never blurs "no such folder" into "empty folder", and a
  folder the depth limit held back says so rather than reading as a leaf.

**Validation:** `cargo test vault_read`, focused cache snapshot tests, and the
full backend checks.

### Vault-qualified mutation core

**Kind:** product capability/domain core; safety-critical.

**Owned paths:** `src/vault_mutation.rs`, `src/vault_error.rs`.

**Public contract:** `VaultMutationCore`, `VaultMutation`, `ensure_mutable`,
`NoteWriteOutcome`, and the transport-neutral `VaultOperationError`. ADR-19
makes this the only seam a write adapter crosses, so the core owns everything
the HTTP and MCP write adapters used to repeat around a `vault/write`
primitive: resolving the Vault ID to a control block and refusing a missing,
disabled, or runtime-less Vault; the mutation capability check; the per-Vault
mutation lock; building the authoritative index off the async runtime;
resolving the slug to an entry and, for `update_note` given an expected
Vault-relative path, refusing with non-retryable `note_moved` when the slug
names another file (#627; the HTTP adapter answers `409`, MCP passes none);
refusing a write to a path this Vault's own
exclusion patterns would make invisible, using the write layer's shared path
normalisers before matching, including `.md` for note targets (#624); resolving the archive prefix from the
Vault's own archive folder or the instance default; running the blocking write
off the async runtime; recording what that write did in the Vault's
`git::WriteLedger`, so the commit that eventually records it can say so
(#249); marking the Vault's published snapshot stale and asking for its Index
and commit turns itself, rather than relying on a watcher (#324); and returning `NoteWriteOutcome` or a structured
`VaultOperationError`. `VaultMutation::with_commit_summary` carries the
caller's one-line description of the change into that record, and
`VaultMutationCore::with_commit_summary` gives one to every target the core
opens, which the transfer handler uses for an upload link's summary (#598). Since #570 (ADR-49) `VaultMutationCore::new`, `VaultMutationCore::from_state` and `VaultMutation::gated` each take a `git::WriteOrigin`, which every record they make carries; the parameter has no default, so an adapter that does not state where its writes come from does not compile. Since #1044 (ADR-62) every record carries a `git::WriteActor` too, which `gated` takes from `VaultAccess::names`. Since #1039 they take the caller's `VaultAccess` the same way, and `gated`, like every operation here, first asks it for `Need::Change`. The web handlers pass `WriteOrigin::web()`, and the MCP tools and the transfer handler pass `WriteOrigin::mcp` with the client's name. The private
`RecordedWrite` trait is what lets `run_write` build the record once for all
eighteen primitives instead of at each of them, and hand the files a write moved
to the Vault's `RecentDeletes` (`follow_moves`, #970). `NoteWriteOutcome` carries the note's resulting layer,
resolved from the `LayerMap` the write's own pre-write index build already
holds rather than from a post-write rescan (#101). `VaultMutationCore` carries a one-shot form — gate, lock, write — for each of
the eighteen primitives, which is what a standalone caller wants:
`create_note`, `update_note`, `append_to_note`, `edit_note`,
`replace_section`, `update_frontmatter`, `rename_note`, `move_note`,
`move_rename_note`, `archive_note`, `delete_note`, `undo_delete`, `import_attachment`,
`move_attachment`, `rename_attachment`, `delete_attachment`, `rename_tag`, and
`delete_tag`. `undo_delete` (#848) takes the `trashed_path` a delete returned and
only looks it up in the control block's `RecentDeletes`, answering non-retryable
`undo_unavailable` when it is not there; `delete_note` remembers a delete there
only for `WriteOrigin::web()`, so an agent's deletes never push a person's out,
and no MCP tool reaches it. `check_attachment_import` is not a mutation: it answers, without
writing, locking, or recording, whether `import_attachment` would refuse a
target before its bytes arrive (the Vault gate, marker and noise refusals, the
path and extension checks, and an existing file that may not be replaced), so
an upload transfer link can be refused when minted (#310). `check_note_upload`
is its counterpart for a note upload (ADR-32, #303): the Vault gate, marker and
noise refusals and `create_note`'s path checks, then with no expected hash a
note already at the path (`write_conflict`), or with one a missing note
(`note_not_found`) or a stale hash (`write_conflict`). `upload_note` is the
redemption: it refuses bytes over the limit or not UTF-8, then runs the
`create_note` write without overwrite, or, under an expected hash, the
`update_note` write (`replace_entry`, shared with `update_note`) on the note it
finds at that path, so both carry the same refusals, normalisation, warnings,
ledger entry and index request as the tools. `is_note_upload_target` is the
one rule for which uploads are notes: a filename ending in `.md`, in any case. Both note-upload paths write the target as named, so `Report.MD` replaces the `Report.MD` note the index lists, by the same `is_note_path` rule the index uses (#637).
`rename_tag` is
the one Vault-wide mutation: without an expected plan hash it plans off the
async runtime and records nothing; with one it
records a single ledger entry for every note it rewrote, so a synced Vault
commits the rename once. `tag_rename_error` maps its three refusals onto their
own codes (`invalid_tag_name`, `tag_shape_unsupported`,
`tag_rename_plan_stale`) and its write failures onto `write_operation_error`.
`delete_tag` (#258) follows the same plan-then-apply path and records one
ledger entry, `delete tag "#<tag>"`; `tag_delete_error` maps its refusals onto
`invalid_tag_name`, `tag_has_nested_tags`, `tag_used_inline`,
`tag_shape_unsupported`, and `tag_delete_plan_stale`.
It also answers `write_capabilities`, which deliberately does *not* gate on mutability:
a Vault that refuses writes has to answer that question rather than fail it.
`WriteCapabilities` carries three answers, not two: `mutate_capable`,
`vault_writable`, and `atomic_compare_and_swap`, which reports whether the
Vault's filesystem can commit a save in one step. It does not speak for moves,
which lose theirs on FAT while saves keep it (#911). That third one
answers for the filesystem rather than for the Vault's permissions, so it is
`None` only where the filesystem could not be asked and is never `Some(false)`
for a Vault that is merely read-only (ADR-26, #345). An I/O write failure and
a `write_recovery_required` failure are both logged server-side before being
mapped, so neither reaches only the client's log. `write_operation_error`
maps `WriteError::HeadingNotFound` onto non-retryable `heading_not_found` (#625), which the HTTP error mapper treats as `404` and MCP preserves in its structured refusal. It also maps a link rewrite the planners refused (#360) onto
`link_rewrite_unsupported`, not retryable, with every affected note named in
the message; the HTTP adapter answers it with `409`, as it does `undo_unavailable`. A caller whose critical section spans several
operations on one Vault builds a `VaultMutation` with `VaultMutation::gated`
and takes the lock itself through its `acquire_mutation`: the MCP `batch` tool
holds one Vault's lock for a whole call, and `tokio::sync::Mutex` is not
reentrant, so an operation on a `VaultMutation` never re-takes the lock.
Reusing a control block the adapter already resolved also keeps every
operation in one batch on a single Vault generation. `VaultOperationError` is the `{code, message, vault_id?, retryable}`
envelope every surface already reported; it was the HTTP adapter's
`VaultApiError`, which remains as an alias in `handlers/vaults.rs` (with the
axum-shaped `respond`) — the spelling the sibling `/api/v1/vaults/...`
adapters use, now that #187 has moved the collection routes onto the core's
own name.

**Scope:** #184 proved the shape on `update_note` and `archive_note`; #186
brought the remaining thirteen primitives and write-capability discovery here,
and the adapters' own index-build, entry-lookup, marker- and noise-refusal,
filename-replacement, and write-error helpers disappeared with them. The free
function `write_operation_error` is public because the MCP
`list_note_attachments` read tool calls a `vault/write` function without being
a mutation and must not grow a second copy of that translation.

**Consumed dependencies:** the filesystem rename-flag capability
(`src/rename_flags.rs`), which `write_capabilities` asks for the Vault's
`atomic_compare_and_swap` answer, `vault/write` primitives (unchanged),
`VaultReadCore::control_block` for the Vault gate, `VaultControlBlock`'s
authoritative index and mutation lock, `VaultControlBlock::mark_snapshot_behind_write`
(which labels the Vault's published SQLite snapshot stale through the cache's
`mark_vault_snapshot_behind_write`) and `VaultControlBlock::report_write` (which
sends the Vault ID on the watcher intent channel so the server requests Commit
and Index turns) (#324), `VaultControlBlock::intent_log`, which every
multi-note write receives (#631, ADR-51), `VaultControlBlock::recent_deletes`,
which `delete_note` fills and `undo_delete` reads (#848), `AppState::vault_archive_prefix`,
and the live settings snapshot.

**Consumers:** `handlers/vault_write.rs` (all nine routes) and
`mcp/tools/write.rs` (every write tool standalone, and every one except
`rename_tag` and `delete_tag` inside `batch`).
Each is a wire-shaping adapter: it parses transport input, calls this core
once, and maps the typed outcome or the structured error onto a status code or
a JSON-RPC failure. The core has no route or tool ownership.

**Coordination paths:** `src/lib.rs` (module export),
`src/handlers/vaults.rs` (the `VaultApiError` alias and its axum `respond`).

**Invariants:**

- Writes stay inside `vault/write` (ADR-03); this core orchestrates, never
  implements, a mutation.
- Optimistic concurrency by expected content hash is unchanged, as is the
  `batch` hash chain.
- No trait seam formalises the core; it is a plain struct (ADR-13).
- Blocking work is offloaded here, so every surface offloads it.
- A caller holding the mutation lock is what serializes writes to one Vault;
  the core never re-takes a lock a caller already holds. A caller needing more
  than one Vault's lock at once takes them sorted by Vault ID, before any work
  runs (ADR-25); `batch` is the only such caller.
- A planned text rewrite commits against the content hash read when the plan
  was built (`TextRewrite::original_hash`), never against the journal's own
  re-read, so a concurrent save landing part-way through a multi-note apply is
  a `Conflict` rather than a silent overwrite (#321).
- Wire shapes stay adapter-owned: HTTP sanitizes a `write_failed` message,
  MCP reports it, MCP reports `noise_excluded_write` and `layer_marker_write`
  at the protocol level as invalid parameters while HTTP answers `400`, and
  none of those meanings lives in the core.
- Argument-shaped complaints stay adapter-owned too, because the two
  transports word them differently: an empty required field, a `new_title`
  carrying a path separator, the `replace_section` mode spelling, and the MCP
  base64 envelope are all parsed before the core is called.

**Validation:** `cargo test vault_mutation`, the adapter mapping tests
(`cargo test handlers`, `cargo test mcp`, `cargo test server`), and the full
backend checks.

### Vault collection management

**Kind:** product capability/domain core.

**Owned paths:**

- `src/vault_management.rs`
- `src/vault_management/adding.rs`
- `src/vault_management/described_source.rs`
- `src/vault_management/placing.rs`
- `src/vault_management/public_demo.rs`
- `src/vault_management/removed_and_given.rs`

**Public contract:** `VaultCollectionManagement`, the collection wire types
(`VaultSummary`, `VaultDiscoveryResponse`, `VaultMutationResponse`,
`VaultScheduleResponse`, `RegistryRecoveryInfo`), the two definition inputs
(`CreateVaultRequest`, `EditVaultRequest`, with `HttpsCredentialsInput` and
the three-state `HttpsCredentialsPatch`), and `parse_vault_id`. `demo_report` (#1052) counts for the "Public demo" page what
visitors would see, and names the Vaults that keep a demo from starting. This is the
one place a Vault definition changes, so it owns the sequence every change
runs — commit to the registry, reconcile the live runtime through its
foreground-mutation safe boundary, then answer from a single collection
snapshot so the reported `collection_revision` and the returned Vault's status
can never disagree — plus `list` (with its authenticated and demo
projections), `create`, `edit`, `set_enabled`, `disconnect`, the manual
`sync`/`retry`/`refresh` controls. Since #267 `sync`/`retry` choose the operation from what the Vault
actually has: a remote sync through `ManagedGitScheduler` for a Vault with a
remote, and a `VaultWorkKind::Commit` request (plus a clear of that Vault's
`git::CommitCooldown`, because an operator asking explicitly is exactly the
case suppression must not swallow) for one that keeps history but has no
remote. `capability_unavailable` narrowed with it: it now names only a Vault
with no Git at all, not every Vault with no remote. Since #641 `retry` on a
`Local` Vault is no longer refused: it calls
`VaultControlBlock::retry_local_content`, requests an Index turn once the
folder reads, and answers retryable `vault_unavailable` carrying the
activation error's message when it still does not. `refresh` re-probes a
Local Vault's folder before its `browse` check. `sync` still refuses a
`Local` Vault.
`publish_recovery` (ADR-30) admits a `VaultWorkKind::Recovery` request only
while the Vault's runtime reports the `publish_recovery` capability, refusing
with `capability_unavailable` otherwise, and `VaultSummary` carries the
runtime's `recovery_branch` status on an authenticated read and withholds it
from the demo projection. `VaultSummary::index_turn` (ADR-35) copies the
runtime's place in the indexing lane onto both projections, the demo's
included, since it is status rather than deployment detail.

`list()` also fills `link_style` and `link_path_form` (ADR-33) on an
authenticated read, read from each active Vault's directory through
`vault::vault_link_style` on every listing, and leaves them absent for a
Vault it cannot read, in the demo projection and on mutation responses.
Without an Obsidian settings file that read walks the Vault's catalog and
re-reads every note changed since the last listing, so both adapters (`GET /api/v1/vaults`, MCP `list_vaults`) run `list()` on
the blocking pool.

`VaultSummary` carries two optional RFC 3339 UTC timestamps
alongside the status fields — `last_checked_at` and `next_attempt_at`, read
from `git::ManagedGitScheduler::polling_clock` — so a caller can tell a Vault
that polled and found nothing from one that is not polling at all, which the
status fields alone cannot express. `last_checked_at` reports when the last
interval-arming turn *finished*, whether it succeeded or failed: a failed
check is still a check, and `git`/`git_error` already say which it was, so
naming it after a sync would report one for a Vault that has only ever failed
to authenticate. Both are absent for a source with no remote to poll and in
the demo projection, which withholds operator deployment detail;
`last_checked_at` is additionally absent until a turn completes, while
`next_attempt_at` is always present for a tracked Vault, because one that has
never completed a turn is due immediately rather than unscheduled. Failures leave as the transport-neutral `VaultOperationError`
(ADR-19). Creating a Vault never writes into its folder: a `Local` Vault on an
empty directory stays empty (ADR-40). An edit
whose `https_credentials` was `Replace` additionally requests an immediate Git
turn and notifies a definition change, because `VaultDefinition` equality
cannot observe a credential value change (#97's and #98's reopening
findings).

An edit that changes a managed Git Vault's source identity (#639) goes
through `VaultRegistryStore::edit_prepared`: before the change is saved,
`git::retire_managed_checkout` commits the old checkout's pending notes and
moves it into the Vault's `retired-checkouts/` folder, so the next Git turn
clones the new identity. A failure refuses the edit with
`checkout_set_aside_failed` (HTTP `409`), its retryability taken from the Git
error, and nothing is saved or moved; an old checkout that no longer
validates is refused this way too, with a message naming the folder to move
by hand (#802). Once an identity change, or a change of Git mode that the
remembered turn does not survive (`git_status_outlives_edit`, #968), is saved, the Vault's remembered
Git turn is forgotten (`ManagedGitScheduler::forget_persisted_state`), so resuming the
Vault clones at once and shows `pending` rather than the old remote's status;
a refused or failed save keeps it. The move is noted in the registry before
it starts (`note_set_aside`). Right after the save, or the failure of it,
`end_set_aside` reads the list: once the old source is gone from it the old clone stays
in its archive, and otherwise `git::put_clone_back` puts it back. A start of
the server calls the same function for a move that a stop cut off, and
forgets the remembered Git turn when the change stands (#1073). What cannot be
ended is logged with both folders, stays noted for the next start, and holds
back every other change of source, a gift and the deletion of the files: the
old source has to stay on the list until the clone is back. Every set-aside is
logged too, so the report survives a response that is lost. The response's optional
`retired_checkout` (`RetiredCheckoutReport`: the archive path relative to the
state directory, whether notes were committed, and the commits the old
remote lacks) reports what was kept; Settings shows it after the identity
round trip.

`VaultCollectionManagement::within_vault_mount` (#700, ADR-54) is the same
core for a caller that may name a folder on this machine only inside the Vault
mount (`AppState::vault_mount_root`, from `VAULT_PATH`); the MCP
`create_vault` and `edit_vault` tools use it, the HTTP routes use `new`. Its
`create` refuses a `local` path or `existing_git` repository that resolves,
through the operating system first and `vault_registry::canonical_or_normalized`
for a missing path, outside the resolved mount, with non-retryable
`vault_path_outside_mount` (HTTP `403`, never reached there). Its `edit`
checks only a source whose resolved folders (the repository and the folder
read inside it) differ from the stored ones, compared as stored and never
resolved again, or whose kind (`local`, `existing_git`) differs: once against a registry read
before the save, so the refusal precedes the registry's readability error,
and again inside `edit_prepared`'s preparation step against `PendingEdit::previous`,
so a concurrent change cannot slip past. Managed Git is never checked.

Since #1039 the core is built with the caller's `VaultAccess`. `list` gives a
`VaultSummary` its `access` for a person, keeps the Vaults an admin only manages in
`unreadable_vaults` (present for an admin alone), and withholds from who does not
manage a Vault what its owner set. `share` and `stop_sharing` change who opens a
Vault and refuse with `SharingRefused`. `create` records the owner before the
collection takes the Vault in, and `disconnect` ends its grants and keeps the Vault among
the removed ones (#1041). `news` is one
subscriber's `CollectionNews`, which leaves out what they do not see. `finish_setup`,
`come_back_from_service`, `sign_in_after_service` (a setup through the outside service, #1048)
and `remove_person` need the Vault list. `remove_person`, `set_admin`, `add_person`,
`rename_person`, `add_group` and `change_group` (with its `GroupChange`, #1040) have open
pages read the Vaults, the people and the groups again, and `change_agent_key` and
`cancel_agent_key` have agents read their tools again, so a door calls these and not
`PeopleAccess` for them.

What follows a saved change runs to its end whoever is listening (#1077): `create`, `edit`,
`set_enabled`, `disconnect`, `share`, `stop_sharing`, `bring_back`, `give_away`, `delete_files`,
`remove_person`, `set_admin`, `add_person`, `rename_person`, `add_group`, `change_group`,
`change_agent_key` and `cancel_agent_key` save and follow up in a task of their own
(`to_the_end`). `set_enabled`, `disconnect`, a `bring_back` that is undone and a `create` that is
undone hold a `Leaving` from before the save until the running collection has let go of the
Vault. An edit, a gift or a deletion waits for that in `VaultCollectionRuntime::wait_for_retired`.
A gift turns the Vault off itself and holds none: it has the Vault in the registry (`hold`).

A Vault's owner is saved after the Vault is, so `begin_add` (`adding.rs`) notes first who that
is and which folder is about to be made, and `settle_stopped_adds` ends at the start of the
server what a kill left. The Vault gets its owner and its entry, and a folder that no Vault
uses goes when nothing but Hatchdoor's empty clone is in it. An add by an agent whose key had
ended by then is undone, unless somebody put something in the folder that was made for it. Of a
folder that was there nobody can tell, so that Vault goes to the removed ones. A Vault with no
note stays as it is, so one nobody owns any more does
too.

Since #1041 a caller names where a Vault is with a `DescribedSource`, the registry's
`VaultSource` with two differences: `new_folder` asks for an empty folder, and the paths of
the others are optional. `create` places it (`placing.rs`). `new_folder` and `managed_git`
go into the caller's home folder, and only an admin
connects a folder that is there. An agent adds one with a key at manage, which counts as somebody who is no admin, and names a
folder only with an admin key, inside the mount (#1043). Without a people folder `new_folder` is refused with
`no_people_folder`, and an admin's `managed_git` goes into the state folder
as in 2.x. A clone in a home folder is listed as `existing_git`, with `downloaded: true` in
the `VaultSummary`. For an owner who is not an admin the summary and every refusal leave
out the path, and an edit of theirs that sends one is refused.

`removed_and_given.rs` is an admin's: `removed_vaults`, `bring_back`, `give_away`,
`forget_removed` for one whose folder is gone, and `delete_files`, the last for a signed-in
admin after proof. `removed_vaults`, `bring_back` and `give_away` have an MCP tool for an admin
key (#1043); the other two refuse an agent. `edit`, `set_enabled` and `publish_recovery` leave an
entry in the activity record when they changed something. `settle_stopped_moves` ends at the start of the
server what `give_away`, or an edit that sets a clone aside, left half done when it stopped.
A clone that Hatchdoor made and that keeps its new folder after a stopped gift is noted there
as such (`PeopleAccess::note_clone_moved`, #1073). A move or
a deletion holds the Vault in the registry, takes it out of the running collection, moves
or deletes, and changes the record last. A caller that
goes away leaves no folder between two places. What cannot be moved whole is refused for
both: part of a repository the operator made, a folder that holds another Vault or is inside one, and one
that holds a folder of Hatchdoor's own.

Discovery reports registry recovery as `recovery` when the persisted registry
file itself is unreadable, and lists no Vaults then (#150). The
credential-replacement retry skips a disabled Vault, which would otherwise
gain a Git schedule entry that disconnect never deactivates (#325).

**Scope:** #187 moved this out of `handlers/vaults.rs`, where the seven MCP
management tools reached it by calling handler functions with hand-built axum
extractors and decoding the HTTP response body. No wire shape changed.

**Consumed dependencies:** `VaultRegistryStore::{load, new_vault_id, add_as, note_add, forget_add, forget_made, adds_under_way, edit_prepared,
enable, disable, disconnect, remove, removed, bring_back, forget_removed, take_off, hold,
settle, note_move, forget_move, forget_move_along, moves_under_way}`, `PendingEdit::note_move`,
`to_the_end`, `home_folders`, `folder_move`, `git::home_clone`, `git::{retire_managed_checkout,
retire_home_clone, put_clone_back}` and
`git::config::{author_defaults, resolve_commit_identity}`, `VaultCollectionRuntime::{snapshot,
reconcile_and_reconstruct_and_wait_for_mutation_boundary, runtime,
notify_definition_changed, notify_access_changed, changed_since, begin_leaving, wait_for_retired,
subscribe_revisions}`, `PeopleAccess` and `VaultAccess`,
`ManagedGitScheduler::{sync_now, retry_now, polling_clock}`,
`vault_runtime_state::{format_timestamp, VaultRuntimeStateStore}` (the store only at the start of
the server, #1073), `VaultWorkCoordinator::request`,
`vault::{vault_link_style, count_link_forms}`, `VaultControlBlock::{vault_path,
authoritative_catalog}` for the link style, `vault_registry::canonical_or_normalized`
for the mount rule, and `AppState`'s composed handles including `demo_mode` and
`vault_mount_root`.

**Consumers:** `handlers/vaults.rs` and `handlers/removed_vaults.rs` (every `/api/v1/vaults`
and `/api/v1/removed-vaults` route),
`handlers/people.rs`, `handlers/people_page.rs`, `handlers/groups.rs` and
`handlers/agent_keys.rs` (the changes to people, groups and agent keys), and
`mcp/tools/read.rs` (`list_vaults`, `create_vault`, `edit_vault`,
`enable_vault`, `disable_vault`, `disconnect_vault`, `sync_vault`,
`retry_vault`, `publish_recovery_branch`, `refresh_vault`) and `mcp/tools/managing.rs`
(`share_vault`, `stop_sharing_vault`, `give_vault`, `list_removed_vaults`,
`bring_back_vault`, and the changes to people, groups and agent keys).
`POST /api/v1/vaults/{vault_id}/recovery-branch` and `publish_recovery_branch`
pair onto `publish_recovery` the same way. `POST /api/v1/vaults/{vault_id}/refresh` and
the `refresh_vault` MCP tool (#228) are the same single call onto `refresh`,
the way sync and retry pair across the two surfaces. Each is a wire-shaping
adapter: it parses transport input, calls this core once, and maps the typed
response or the structured error onto a status code or a structured tool
error. No MCP tool calls a handler function or decodes an HTTP response for
Vault management. `mcp/results.rs` aliases the collection wire types as its
management tool result types, so the advertised `outputSchema` is generated
from the same structures the core returns.

**Coordination paths:** `src/lib.rs` (module export).

**Invariants:**

- HTTPS credentials never appear in any projection, error, or status;
  `credential_configured` is the only signal (#133).
- A demo with a demo person lists what that person's list has, and
  `src/demo_answers.rs` then leaves the folders and Git addresses out (#1052).
- A demo with nobody picked lists only enabled Vaults and withholds `source`, exclusion
  patterns, archive folder, commit identity, and runtime error details (#109),
  and reports per-Vault `capabilities` as what an unauthenticated visitor may
  do rather than as derived: `mutate`, `pull`, `push`, `retry`, `commit`, and
  `sync` are false, because the demo guard refuses every route behind them
  (#243, extended by #267's two new capability flags). `browse` and
  `search` stay derived, and the four status fields, `local_content` included,
  keep describing the Vault.
- An instance-side failure is logged with its detail and reported with a
  sanitized message here, so neither surface can leak a filesystem path by
  skipping the scrubbing.
- Every registry mutation reconciles within the same call, so the collection
  revision and the SSE stream never lag a commit.
- Status codes, rejection wording, the demo-mode refusal, and the SSE
  `Event`/keep-alive framing stay adapter-owned; none of those meanings lives
  in the core. The revision channel the stream publishes from is reached
  through `subscribe_revisions` here, so the adapter never reaches past a core
  into the runtime (ADR-19).
- ADR-07, ADR-09, ADR-13, ADR-19.

**Validation:** `cargo test vault_management`, the adapter mapping tests
(`cargo test vaults`, `cargo test mcp`, `cargo test server`), and the full
backend checks.

### Cache and query read model

**Kind:** infrastructure/read model.

**Owned paths:**

- `src/cache/mod.rs`
- `src/cache/chunk_ops.rs`
- `src/cache/keyword.rs`
- `src/cache/migrate.rs`
- `src/cache/parse.rs`
- `src/cache/populate.rs`
- `src/cache/prose.rs`
- `src/cache/schema.rs`
- `src/cache/queries/mod.rs`
- `src/cache/queries/graph.rs`
- `src/cache/queries/metadata.rs`
- `src/cache/queries/search.rs`
- `src/cache/vault_snapshots.rs`

**Public contract:** `SqliteCache`, `ReadConn`, `BuildOptions`, `SemanticHit`,
and the methods implemented on `SqliteCache`. It also holds Search's
`CloseMatchMemory` and gives it `vault_passage_stamp` and
`for_each_default_vector` (#846). The read queries are the
Vault-qualified snapshot lookups, the evaluation binaries' `semantic_search`
and `fts_search_notes`, `read_note_by_slug`, and the link and backlink queries;
the scope-less stats, explorer-tree, recently-modified, read-by-path,
demoted-layer, note-summary, health-check, graph, and layered/filtered
search variants are retired. The crate-private
`vault_snapshots` seam owns Vault-ID-qualified candidate publication,
stale/participation state, attempt ordering, and Vault-local disposal in the
shared cache. `mark_vault_snapshot_behind_write` is the one stale-marking
call that begins no attempt, so an Index turn already building still
publishes; its caller holds the Vault's mutation guard, which is what lets
that turn's own freshness verdict stay correct (#324). A published `VaultSnapshotRead` is structural: notes, links,
tags, and the layer catalog. Each note row carries its file's `extension` as
spelled on disk, read from the indexed path, and `VaultSnapshotNote::file_path`
puts it back on the extension-free `relative_path` for Git dating and query
file fields (#675). An Index turn treats a note whose file path changed, even
only in its extension's case, as changed, so that path stays current. It carries no chunks — search reads those and
their vectors through its own SQL rather than through a snapshot, so the
`vault_chunk_vectors` join every collection read used to pay for is gone —
and it carries note bodies only when the read asks for `NoteBodies::Load`.
Frontmatter properties are parsed unless the pinned read asks for
`NoteProperties::Omit`, which search does because it never returns them;
`vault_snapshot_embeds_demoted_layers_on` reads the generation's
`embed_layers` stamp on the same pinned read (#328).
Detailed statistics load bodies to count words and images; broken-link findings load them to scan unresolved targets (#575). Bodies come back from the same pinned read as the note
list so a projection can never pair one generation's rows with another's
text. Publication carries the caller's freshness verdict rather than
assuming `Fresh`, and `MutationGuardHandoff` is how an Index turn hands its
Vault read lock through a build: released at the read/embed boundary, retaken
to answer that verdict under one acquisition with the publication it labels
(issue #223). `parse` is currently public and
also supplies parsing/hash behavior to vault indexing, and its
`frontmatter_span`/`parse_frontmatter_metadata` parsing to the shared write
layer's frontmatter merge, and `frontmatter_span` to the Bundled manual, which
strips each page's frontmatter. It is also the single home of the Markdown
code-region scanner. `prose.rs` (`content_lines`, #970) reads which lines are
code as the web app's parser does, a fence or an indented block inside a quote, a
callout, a list item or a footnote included, where a line's own text begins
past those marks, and whether it carries on the paragraph above it (#997).
`parse_fence_marker` recognizes a
fence delimiter. The Vault link readers and every rewriter of links read their
lines from `content_lines`. `parse_fence_marker` serves
the saved-query reader, the Section rule and chunking's
`fence_marker`, of which the last two also refuse a marker indented four spaces or by a tab (#635). It lives here
because what indexes a thing and what rewrites it have to agree on what
counts as code: an indexer that reads a hashtag inside a fenced block as a tag
while a rewrite refuses to touch it makes a Vault-wide tag rename look
half-applied (#248, unblocking #242). The copies merged here were behaviorally
identical, so consolidating them changed nothing; the point is that the next
correction lands in one place instead of three. Inline-tag recognition has
two forms over one walk: `extract_tags` stores what the index calls a tag, and
the crate-private `inline_tags` returns the same tags with the byte range each
occupies in the note, for the Vault-wide tag rename (`vault/write/tags.rs`,
#242) to edit. Both read their lines from `content_lines`, as links do, so a
hashtag in any code block it knows is no tag (#982), and the rename cannot
touch a hashtag the index would not store, or miss one it would. A tag split by an inline code span is recognised
but has no range, because no single run of text spells it.
`ReadSnapshot` is the crate-private pinned-read seam used where participant
metadata and cache queries must observe one published generation. Its keyword
time limit installs a SQLite progress handler on that lease; committing checks
the same deadline, and returning the lease clears the handler before reuse.
`open` checks physical integrity with `quick_check(1)` before trusting a file.
Read guards report `SQLITE_CORRUPT` and `NOTADB` before a rollback clears the
error; writer acquisition and cache-publication failures report them too.
`wait_for_corruption` and `recover_corruption` are the crate-private recovery
seam consumed by Vault work execution. Reporting only signals: recovery runs
elsewhere, under the model epoch, drains all read leases, closes pooled and
writer handles, quarantines the file and sidecars, then recreates the schema.
New operations refuse while recovery is replacing those handles. A failed
recovery stays unavailable and is retried by the executor's waiter.

The shared frontmatter parser accepts a leading UTF-8 BOM while retaining byte
offsets into the original file. It refuses inner YAML over 16,384 bytes before
parsing and reports an unclosed block as invalid. `fts_query_terms` uses at most
8,192 bytes and 64 case-insensitively distinct terms, in first-occurrence order,
NFC-normalised before splitting, and keeps at most 24 characters of a term
holding CJK, kana, Hangul or Thai; query construction and compact snippets
share those same bounded terms.

The crate-private `keyword` module decides how the keyword index reads CJK
ideographs, kana, Hangul and Thai (#634). `keyword_index_text` rewrites each
run of them as overlapping two-character tokens followed by the run's last
character, and NFC-normalises all text; it returns `None` when the result is
the chunk text itself, which is then not stored twice. `keyword_query_phrase`
gives a query term the same rewrite as an FTS5 phrase, leaving out the lone
last character of a run that ends the term and turning a one-character final
run into a prefix. `is_bigram_char` and `run_units` are consumed by
`search/compact.rs` so a snippet finds the word the index matched. The
offline evaluation's legacy `note_fts` is not rewritten, so a CJK query there
finds only text whose pairs happen to be separate tokens.

**Consumed dependencies:** Vault IDs and index/types, the Vault read model's bounded
`read_note_text` for every note an Index turn reads (#670), chunking, embeddings, SQLite,
FTS5, and sqlite-vec, and Search's `CloseMatchMemory` and `PassageStamp`, held for it (#846). Its tests capture log lines with runtime composition's
test-only `config::log_capture` (#535).

**Consumers:** application state/reindexing, runtime composition's per-Vault
Index dispatch, the Vault-qualified mutation core (which reaches
`mark_vault_snapshot_behind_write` only through runtime composition's
`VaultControlBlock::mark_snapshot_behind_write`, #324), Vault-qualified read projections, the Vault-qualified search
core, handlers, MCP reads, evaluation tooling, and diagnostics.

**Coordination paths:** `src/app_state.rs`, `src/vault_runtime.rs`,
`src/vault_read.rs`, `src/search/**`, `src/vault/index.rs`, `src/chunk/**`,
and embedder identity/dimensions.

**Invariants:**

- A chunk row's `content` holds `Chunk::stored_content`, the text with fence marker lines, and the keyword index is built from that column, read through `keyword_text` where the chunk has one (the `vault_chunk_keyword_source` view, with the tokenizer `unicode61 remove_diacritics 2` plus Thai vowel and tone marks as token characters); vectors and `content_hash` come from `Chunk::content`, the text without them (#532). The `chunk_stored_text` metadata key names the shape of the stored text. A build that finds a different value, or none, sends every note through the write path once, which re-chunks it and reuses its vectors by hash, so a change to the stored shape costs no embedding and no schema bump.
- An Index turn reads no note over `MAX_NOTE_BYTES`. Such a note keeps a row,
  so the explorer lists it, with empty content, no chunks, links or tags, and
  the content-hash marker `oversized`, which no real hash equals: the note
  reads as unchanged, unread, while it stays over the bound, and is chunked
  again once it shrinks (#670).
- An Index turn drops the row, chunks, links and keyword text of a note the
  scan listed that is no longer a regular file when it is read, such as a
  FIFO swapped in after the scan, as the next scan would, which no longer
  lists it. Search then never serves text every exact read refuses (#672).
- An Index turn indexes a note whose bytes are not UTF-8 with them replaced
  (`String::from_utf8_lossy`), so it keeps its row, chunks and links and the
  totals count it, matching `find_text`'s lossy read; only a note that cannot
  be read at all is skipped for the turn (#637).
- SQLite is rebuildable and never authoritative (ADR-01).
- Publication never rewrites a stored vector: a changed note's chunk rows are
  deleted and inserted under new, rising ids. Search's kept baselines rely on
  it, and on every wipe or recovery of the tables, which starts the ids over,
  calling `CloseMatchMemory::forget_vaults` (#846).
- `for_each_default_vector` reads the block tables sqlite-vec keeps behind
  `vault_chunk_vectors`, because a row-by-row read costs about 0.4 ms a vector.
  A test holds it to the public table, so check it on a sqlite-vec upgrade.
- Keep embedded SQLite, FTS5, sqlite-vec, WAL, one writer, and pooled
  query-only reads (ADR-06).
- The reader pool is a ceiling on live SQLite handles, not a load-shedding
  policy. A caller at `MAX_READ_CONNECTIONS` waits up to `READ_LEASE_WAIT` for
  a slot and only then reports the pool as exhausted, so no read holds a slot
  across slow work that does not touch the database. Embedding in particular
  runs before the search core takes its snapshot: holding a slot across the
  embedder's inference lock let four concurrent searches starve every other
  read. Waiters are woken one at a time and not in arrival order.
- The `note_metadata` shape stamp sends every note through the parser once when
  its rules change, without changing its content hash or re-embedding unchanged
  chunks. It travels with candidate and published snapshot metadata, so an
  upgrade repairs cached BOM metadata even when the note itself did not change.
- Schema or embedder identity mismatch rebuilds rather than mixing data, with
  one exception (ADR-50, ADR-52): a cache on a version `migrate.rs` has a step from
  (back to the latest release's) is left alone at open and migrated right
  after `reset_if_embedder_changed`
  has found the same embedder identity. A cache whose identity did not change
  but whose vector tables (`vector_dimension`) are not the model's size,
  which in practice means one with no stored identity, since a cache opens at
  768 before the model is known, is rebuilt at the model's size (ADR-56). An
  Index build asks the embedder for its `preferred_batch_size` and, when
  `last_failure_was_server_wide` after a failed call, returns that error
  instead of skipping the note, so nothing is published. Runtime composition calls
  `prepare_for_embedder` when a model loads and before it installs it, so no
  search reaches a cache still waiting to migrate. If that call fails, the
  model is installed anyway and semantic search reports `search_unavailable`
  until an Index turn's own model check succeeds. Two steps exist, and a
  version 12 cache runs both in one transaction. 12 to 13 (#634) fills
  `vault_chunks.keyword_text` from the stored chunk text and rebuilds only
  the keyword index. 13 to 14 (#655) drops `normalized_title` and
  `normalized_relative_path` from `notes` and `vault_notes`, with their four
  indexes, which nothing read once the cache's wikilink resolver went (#653).
  Neither writes a vector table. The migration commits only once ADR-50's
  row-count, identical-vector (a BLAKE3 digest of every vector row before and
  after), Vault-mapping and self-retrieval checks pass, the note rows per
  Vault are the same before and after, the keyword index holds one entry per
  chunk and passes FTS5's `integrity-check`, and `PRAGMA integrity_check`
  passes; any failure wipes and rebuilds. Seeding a candidate never copies a
  snapshot's recorded `schema_version` over the candidate's own. A schema
  bump adds a step; a step is deleted once its starting version is older than
  the latest release's (ADR-52).
- No vec0 table has a TEXT metadata column: sqlite-vec leaks the SQL it
  formats for every write and delete of one (#600). The per-Vault vector
  tables file each vector under an integer `vault_key` from `vault_keys`,
  which keeps a Vault's key across publications; text is allowed only as a
  partition key or a `+` auxiliary column. The cache keeps no headings
  table (#308).
- A refresh commits a coherent new read snapshot.
- Shared semantic vectors have one embedder identity and dimension; a mismatch
  wipes the disposable cache before any partial rebuild can participate. The
  one identity change that keeps it is a revision marker gained at a start
  whose model files were all already the pinned ones (`ModelFiles`,
  `prepare_for_embedder`, #693): the identity is rewritten in the shared
  stamp, every Vault's snapshot metadata and saved progress in one
  transaction.
  The cache-wide model epoch covers snapshot and legacy builders, and stamps
  the shared identity atomically with snapshot participation.
- Every shared snapshot row and relationship is Vault-ID-qualified; failed
  replacement retains the prior snapshot as stale, disabling removes only
  participation, and disconnect deletes only that Vault's disposable rows.
- Publication writes only what differs from the published generation, in
  one transaction (#827). A note is compared by a digest of its row and its
  chunks with their keyword text and vectors. A matching note keeps every
  row and id; a changed note at the same path has its row updated and its
  chunks and text replaced, so links other notes hold to it stay; a note
  that left or moved is deleted and the new and moved ones copied in; links,
  tags and snapshot metadata are synced as set differences. The snapshot row,
  the Vault key and the shared embedder stamp are written only when their
  value changes, so a turn that changed nothing commits nothing. The result
  equals the candidate's generation whatever changed.
- Saved embedding progress (`vault_embedding_progress`, ADR-35) is disposable
  and never searchable. An Index turn saves the vectors it computes there as it
  goes, at least every `SAVE_EMBEDDINGS_EVERY` of embedding and whenever the
  build ends, without holding the Vault's mutation guard. A later turn reuses
  a saved vector only for an identical embedding input under the same
  embedder identity and embed-layers policy, and prunes rows its workload no
  longer needs, unless a note failed to read or prepare (then rows wait for
  the next clean pass or the next searchable publication). Each build
  discards every Vault's rows saved under another embedder identity. A
  searchable publication deletes the Vault's rows in its own
  transaction; a structure-only one keeps them. Saves belong to their
  turn's snapshot attempt and stop once it is superseded. Disconnect begins
  an attempt before it deletes them, so a turn still embedding a removed
  Vault neither saves nor publishes afterwards. Disconnect deletes them,
  disabling keeps them, and `snapshot_vault_ids` enumerates them so
  reconciliation can clean up a Vault removed before its first publication.
  A build given an `IndexYield` stops before its next chunk once it has
  embedded for its slice and another Vault waits, or at once when the
  yield's stop question says its Vault is stopping; it publishes nothing,
  flushes its saved progress, and reports `SnapshotPublication::Paused`
  without marking the retained generation stale again.
  The table has no foreign key to `vault_snapshots`, whose row disconnect
  deletes.
- A population pass drops every cached note row that will not still hold its
  slug when the pass ends - the notes that left the Vault and the notes whose
  slug moved to another path - before it writes any row. A slug is unique and
  migrates between paths whenever a note is added, moved, or renamed beside a
  same-named sibling, so releasing it late fails the whole turn (issue #226).
- Every line a Vault's build logs, the progress heartbeat thread's included,
  carries that Vault's `vault_id` and never its name, path, or remote. The ID
  travels on `BuildHandles` and the heartbeat receives the build's span
  explicitly, because a span does not follow work onto another thread
  (issue #155).

**Validation:** `cargo test cache` and full backend checks. Schema/population
changes require search and application-state tests too.

### Chunking

**Kind:** infrastructure/indexing policy.

**Owned paths:**

- `src/chunk/mod.rs`
- `src/chunk/chunker.rs`
- `src/chunk/normalize.rs`

**Public contract:** `Chunk`, `ChunkOptions`, `NoteChunking`, `chunk_note`, `fence_marker`, `closes_fence`, and
normalization behavior re-exported by `src/chunk/mod.rs`.
A `Chunk` carries two texts (#532). `content` is what is embedded and hashed: fence marker lines removed, code kept. `stored_content` is what the cache stores and a search hit returns: `content` with a marker line back around each run of code: the block's own opening line, info string included, and a closing run of the same character and length, so a four-backtick block showing a three-backtick example stays one block. A block that a chunk boundary cuts is closed at the end of one chunk and reopened at the start of the next, so each `stored_content` holds whole blocks. Fences follow the Section rule (#635): `fence_marker` reads a run of three or more backticks or tildes after at most three spaces, and `closes_fence` ends a block only at a run of the same character at least as long. A chunk's `heading_path` is the path `NoteSections::heading_paths` gives the last heading of level one to three before the chunk's text, so it is always a path `get_note_outline` lists.

**Consumed dependencies:** Markdown text and tokenizer-aware splitting, the read model's crate-private `NoteSections` (heading paths) and `cache::parse::parse_fence_marker` (fence markers) (#635).

**Consumers:** cache population, evaluation/index microbench tooling, and Runtime Search's compact snippet (`fence_marker` and `closes_fence` only).

**Coordination paths:** cache population, embedder token limits, and evaluation
baselines.

**Invariants:** chunk boundaries and contextual text changes alter every
embedding and therefore require deliberate evaluation, not only unit tests. A change to `stored_content`, or to how a note whose file did not change is chunked, needs a new `CHUNK_STORED_TEXT_SHAPE` value in `src/cache/populate.rs`, which re-chunks existing indexes once; a chunk whose embedding input (text and contextual header) is unchanged keeps its vector and the rest are embedded again. Only a change that leaves `content` and `heading_path` byte for byte what they were is outside the evaluation rule.

**Validation:** `cargo test chunk`, cache population tests, and relevant eval
commands when retrieval behavior may change.

### Runtime Search

**Kind:** product capability/domain service.

**Owned paths:**

- `src/search/mod.rs`
- `src/search/close_match.rs`
- `src/search/compact.rs`
- `src/search/layer_selection.rs`
- `src/search/vault_scoped.rs`

**Public contract:** the shared search vocabulary `SearchMode` (what a caller
may request), `SearchResponseMode` (what a response reports ran, adding `tag`;
#354), `LayerSelection`, `LayerInfo`, `OutboundLink`, and the two crate-internal tag
primitives `normalize_tag_path` and `tag_matches` (#274). Those two say what a
tag is and what "nested under it" means, which the Vault-read core's metadata
query needs to answer a tag condition the way the indexer stored the tag.
`vault_scoped::tag_results` keeps its own inline copy of the same predicate,
because rewriting it would touch the retrieval path and cost an eval run
(ADR-15) for no behaviour change; the two are held in step by review rather
than by construction, so an edit to either is an edit to both. The Vault-qualified
shared-core contract is `VaultSearchCore`, `VaultSearchRequest`,
`VaultSearchResponse`, and `VaultSearchResult`; it uses the explicit
`VaultScope` and common projection/participant envelope from the Vault-read
core without owning any HTTP, MCP, or frontend adapter. `VaultSearchCore` is
the only search entry point: the scope-less single-Vault `run`, its retrieve
and assemble helpers, and its request/result/response types are retired.
`compact.rs` (#501) adds `CompactSearchResponse` and `CompactSearchResult`, the locating-sized projection of a finished response: the identifying fields, `score`, `layer` and a `snippet` of at most 200 characters in place of `content`, `outbound_links`, `metadata` and `chunk_id`. `CompactSearchResponse::from_full(response, query)` builds it after the core has ranked and capped, so it is not on the retrieval path and cannot change which hits come back, their scores or their order. `VaultSearchRequest` carries no detail level: the core always answers in full and the caller chooses whether to project.
`VaultSearchCore::search_judged` (#846) returns `JudgedSearchResponse`: exactly the answer `search` gives, plus `close_match`, one boolean per Vault compared. A Vault with no result in the answer is compared, at the cost of a lookup, only when no Vault in the answer has a close match. `close_match.rs` works it out: `CloseMatchMemory`, held by `SqliteCache`, keeps the vectors of sixteen meaningless strings per model and one baseline per Vault. The rule and its two numbers were measured on #846 with exactly those strings.

**Consumed dependencies:** `SqliteCache`, its published Vault snapshot/cache
query seam, `Embedder`, the Vault collection runtime, the explicit Vault-read
scope/envelope, vault metadata/types, `cache::parse::fts_query_terms` (the keyword path's own query words, read by `compact.rs` to place a snippet), `cache::keyword::{is_bigram_char, run_units}` (how the index splits CJK, kana, Hangul and Thai runs, read by `compact.rs` for the same purpose), and `chunk::{fence_marker, closes_fence}` (read by `compact.rs` to leave fenced blocks out of one).

**Consumers:** `handlers/vault_collection_reads.rs` (the HTTP consumer, through
`VaultSearchCore::search_judged`, full hits only), MCP search tools (which also consume `compact::CompactSearchResponse`), offline evaluation runners,
`vault_read/query.rs` and the Vault-wide tag rename in `vault/write/tags.rs`
(`tag_matches` only; neither reaches the retrieval path),
`src/server.rs` (`CloseMatchMemory::learn` after a built-in model loads), the
cache (which holds `CloseMatchMemory`),
and future Vault-scoped MCP adapters.

**Coordination paths:** `src/handlers/vault_collection_reads.rs`,
`src/mcp/tools/read.rs`, cache query methods, and frontend Search contracts.

**Invariants:**

- Runtime search defaults to pure semantic retrieval; hybrid and reranking stay
  offline (ADR-05).
- Keyword search uses the cache parser's bounded, deduplicated terms and one
  750 ms SQLite deadline across its pinned snapshot and candidate windows.
  Interrupts return `search_unavailable` with a time-limit message. No expired
  handler reaches the next request, and Semantic search has no new deadline.
- Layer selection must never widen the eligible result set.
- Judging a search describes a finished answer and never filters, reorders or rescores it (ADR-05, ADR-15). Only a semantic search over the default surface, with a model whose `Embedder::close_match_measured` is true, is judged; anything else, and any failure in the comparison, leaves the Vault without an entry and the search as it is. The strings are embedded by `CloseMatchMemory::learn`, which `src/server.rs` runs in the background once a built-in model has loaded; a search never embeds them and is not judged before they are there. A baseline is reused until the Vault's passage count or highest passage id changes, which holds because publication never rewrites a vector in place.
- Changing a string, a number or the set of models judged needs the measurement on #846 again, with queries the rule was not chosen on.
- There is one retrieval path per mode. #210 removed the unreachable note
  metadata filters, the property projection, and the second semantic path they
  selected; a search result's metadata still serializes its `properties` as an
  empty object. Property search is a new feature carrying its own eval
  evidence, never a restoration of that code.
- Vault-qualified search globally ranks every usable Vault snapshot, caps by
  `(Vault ID, slug)`, and never deduplicates equal content or note names across
  Vaults. Staleness is participant status, not a relevance penalty.
- Semantic and keyword per-note-cap selection share one depth policy: each
  progressively enlarges its KNN or FTS candidate window only as needed,
  stopping at candidate exhaustion or the explicit 200-candidate ceiling, and
  the FTS query carries that window as a SQL `LIMIT` (#328). If that bounded
  window is dominated by capped notes, it returns the best available
  cap-compliant partial set without changing ranking.
- A semantic score is the cosine similarity recovered from sqlite-vec's L2
  distance over unit vectors (`1 - d²/2`), so it is monotonic in similarity
  and nonzero for near matches (#328).
- The `#tag` shorthand gives every matching Vault a turn before any Vault gets
  a second, so a Vault with a match is dropped only when `limit` is below the
  number of matching Vaults. It runs as a tag match whatever mode was
  requested, and its response reports `mode: "tag"` rather than echoing that
  request (#354).
- Participants tell the truth about degraded states: a vector-needing search
  reports `not_searchable` for a vectorless generation whatever its freshness,
  and for a selected demoted layer the generation built without vectors
  (`embed_layers=false` in its snapshot metadata). A named layer is judged
  absent only when no selected participant is unavailable; otherwise the search
  degrades to the partial envelope (#328).
- Search reads snapshots with `NoteProperties::Omit`, so it never parses the
  frontmatter it does not return.
- Participant metadata, note projections, and KNN/FTS hits for one search
  response come from one pinned SQLite generation.
- A semantic query is embedded before that generation is pinned, never while
  holding it. Inference is serialized behind the embedder's own lock, so a
  reader slot held across it is a slot no other request can use. The order
  costs an embedding on a query whose Vaults turn out not to participate, and
  reports an unhealthy embedder ahead of a bad layer name or an unavailable
  single Vault, both of which need the pinned generation to detect.
- Outside a tag response, a compact snippet is a verbatim slice of the chunk's prose: fenced blocks are dropped first, marker lines included, found by `chunk::fence_marker` and `chunk::closes_fence`, the rule chunking itself uses (#532, #635), and the blank lines a dropped block leaves are closed up to one. A chunk with no prose has an empty snippet. In a keyword response it is centred on the first place a query word occurs, found by tokenizing and folding the chunk the way the keyword index does (`unicode61 remove_diacritics 2`, with a hyphenated or underscored query word matched as the phrase the keyword path quotes, and a CJK, kana, Hangul or Thai run as the overlapping pairs `cache::keyword` indexes); in a semantic response, or when no word is found, it is the start of the chunk. A tag response has no matched chunk: its hit content is the line `Matched tag: #<tag>`, and the snippet is that line. A cut lands on whitespace when there is some in the outer three quarters of the text kept on that side, and otherwise between characters (so a keyword surrounded by unspaced text keeps its context), and never inside a character, a combining sequence, an emoji joiner sequence, a flag or a decomposed Hangul syllable. If the keyword tokenizer or `fts_query_terms` changes, the snippet's matching changes with it.
- A structure-only frontend Search pilot must not modify these paths.

**Validation:** `cargo test search`, focused Vault-scoped and cache query tests,
and evaluation-only checks when retrieval semantics change.

### Embeddings and model implementations

**Kind:** infrastructure/external-model seam.

**Owned paths:**

- `src/embed/mod.rs`
- `src/embed/candle_embedder.rs`
- `src/embed/context.rs`
- `src/embed/embedder.rs`
- `src/embed/external.rs`
- `src/embed/fastembed_embedder.rs`
- `src/embed/hub.rs`
- `src/embed/matryoshka.rs`

**Public contract:** `Embedder`, `RuntimeEmbedder`, concrete embedders,
`MatryoshkaEmbedder`, `StubEmbedder`, and contextual-document formatting.
`Embedder::close_match_measured` defaults to false and is true for the built-in
Gemma alone (#846); `MatryoshkaEmbedder` leaves it false.
`Embedder`'s prefixes are owned `String`s, because an external search model's
are the operator's text; `preferred_batch_size` (1 for the built-in models, so
their calls are unchanged), `waits_for_server` and
`last_failure_was_server_wide` default to the built-in behaviour;
`MatryoshkaEmbedder` forwards all three. `RuntimeEmbedder` reports its installed
model's dimension (768 while empty) and takes an external search model through
`set_external`, which reads that model's own prefixes. `ExternalSearchModel`
and `ExternalEmbedder` (ADR-56) speak the OpenAI embeddings call over `ureq`
(HTTPS uses system trust, including `SSL_CERT_FILE` on Linux),
32 texts a request, with a 10-second connect timeout, normalise every vector,
refuse a wrong count or dimension, sort each failure into unreachable (a
shared flag `waits_for_server` reads), refused settings or one input (a
thread-local `last_failure_was_server_wide` reads),
count tokens with `estimate_tokens` (never below the Gemma tokenizer on the
tested scripts), and keep the key out of `Debug`, every message and the
identity, which hashes the address, name and prefixes and ends in the
dimension (`dimension_from_identity` reads it back). Under `cfg(test)`,
`external::fake_server` is a fake OpenAI-compatible server other modules'
tests use. The
ONNX embedders are exported unconditionally; `NomicV2Embedder` and
`Qwen3Embedder` are exported only under the `eval` feature, so a default build
of the crate does not carry them.

**Consumed dependencies:** local model runtimes, tokenizers, and Hugging Face
model files; under the `eval` feature also `candle-core` and FastEmbed's
`qwen3` / `nomic-v2-moe` features.

**Consumers:** cache building, runtime Search, startup/model setup, auxiliary
evaluation binaries, and tests.

**Coordination paths:** `src/model_setup.rs`, cache schema/identity handling,
chunking, Docker model prefetch, `Cargo.toml`'s `eval` feature, and evaluation
documentation.

**Invariants:** local inference only unless the operator names an external
search model in the environment (ADR-04, ADR-56); embedder identity must encode
behavior affecting stored vectors; the `Embedder` trait remains the deliberate
test seam rather than proliferating model abstractions (ADR-13); the production
ONNX embedders are unconditional, while `src/embed/candle_embedder.rs` and the
candle inference stack it needs stay behind the non-default `eval` feature and
must never become reachable from a default build.

**Validation:** `cargo test embed`; `cargo test outbound_https_trust` on Linux;
`just check-full` for the model-loading
tests; cache identity/rebuild tests for identity changes; `cargo clippy
--all-targets --all-features` so the `eval`-gated embedders still compile.

### Reranking

**Kind:** offline evaluation infrastructure.

**Owned paths:**

- `src/rerank/mod.rs`
- `src/rerank/fastembed_reranker.rs`
- `src/rerank/reranker.rs`

**Public contract:** `Reranker`, `FastembedReranker`, `StubReranker`, and
`RerankedHit`.

**Consumers:** evaluation tooling only.

**Coordination paths:** `src/eval/**` and `src/bin/eval.rs`.

**Invariant:** reranking must not enter the runtime search path without
superseding ADR-05.

**Validation:** `cargo test rerank`, relevant eval runner tests, and `just
check-full` for the model-loading tests.

### Git synchronization

**Kind:** infrastructure/background capability.

**Owned paths:**

- `src/git/mod.rs`
- `src/git/changes.rs`
- `src/git/commit_cooldown.rs`
- `src/git/config.rs`
- `src/git/home_clone.rs`
- `src/git/managed_checkout.rs`
- `src/git/managed_sync.rs`
- `src/git/managed_task.rs`
- `src/git/message.rs`
- `src/git/note_history.rs`
- `src/git/sync.rs`

**Public contract:** `GitMode` (`off`/`local`, carried only by the legacy
first-boot import — the instance-wide runtime lane is gone, #185), `GitConfig`,
write-record/message types (`WriteRecord`, `WriteOrigin`, `WriteActor`, `WriteLedger`,
`PendingBatch`, `build_commit_message`), commit outcomes and errors (including
`GitError::ManualRecovery` for repository operations that cannot be proven
Hatchdoor-owned), and the local repository operations `validate_repo`,
`validate_local_repo`, `init_local_repo`, `commit_local`,
`has_uncommitted_changes`, and `run_local_history_git_turn`. Since #249
`run_local_history_git_turn` takes the Vault's `&WriteLedger` and names its
commit from the batch waiting there, restoring that batch when the turn finds
nothing to commit. Only the last
three are on a live path; `validate_repo`, `init_local_repo`, and
`has_uncommitted_changes` lost their production callers with the settings
lifecycle and the boot-time legacy validation in #185 and are retained
deliberately by that ticket's explicit keep list. The crate-private
`parse_mode` and `non_empty_setting` helpers serve the startup parse of the
legacy settings for the demo posture check, and `non_empty_setting` also feeds
`author_defaults`, read on every Git turn and by a managed identity change. `resolve_commit_identity` (issue #130)
resolves one Vault's own configured `VaultCommitIdentity`
(`vault_registry.rs`) if set, else the instance-wide
`HATCHDOOR_GIT_AUTHOR_NAME`/`HATCHDOOR_GIT_AUTHOR_EMAIL` defaults; the Vault
work executor's `dispatch_git_turn` calls it once per turn, before
planning any of the branches below, so every commit this boundary makes
for a Vault — managed-Git, existing-Git remote-sync, or existing-Git
Local-history — honors that Vault's own identity. `commit_local` commits without network
access into the repository at `GitConfig::repository_path`, the Vault's
registered repository folder, while staging only the configured Vault
subtree. `validate_local_repo`, `commit_local` and `has_uncommitted_changes`
open exactly that repository and never search upward from it (#678): a Vault
that lost its `.git` would otherwise commit into whatever repository encloses
it. A missing repository is `GitError::RepositoryMissing`, reported as the
non-retryable `existing_git_local_history_repository_missing`. Remote
fetch/integrate/push, unpushed accounting, and interrupted-merge marker
recovery are gone with the instance-wide task
(#185); every remote graph operation this boundary still performs lives in
`managed_sync.rs`, which owns its own conflict and containment rules.
`commit_local` refuses a checkout found mid-merge, mid-rebase, mid-cherry-pick
or mid-revert, or with a conflicted index, as `ManualRecovery` (#323): seeding
its commit index from HEAD would otherwise drop the conflict entries and
commit the conflict markers. `classify_local_history_error` reports that as
the non-retryable `existing_git_local_history_manual_recovery_required` and
leaves the operation for the operator to finish. Its client-visible messages
are fixed per code; the full `GitError`, which names host paths, goes only to
the operator log. This boundary has no wire
surface and no instance-wide lifecycle: `GET /api/git-status` was retired in
#183 along with the Settings console it fed, and the settings handler's
preflight → drain → replacement protocol went with the task itself in #185.
`init_local_repo` takes the vault's configured
cache-database and settings-file paths and derives `.gitignore` entries from
them (only when those paths live inside the vault), appending to an existing
`.gitignore` rather than skipping it.

`ManagedCheckoutLease`, `ManagedCheckoutRequest`, `ManagedHttpsCredentials`,
and `acquire_or_reuse` form the shared-core managed-HTTPS acquisition boundary.
It holds a per-Vault process ownership lease, whose lock goes the moment the
lease is dropped even while a process being started still has a copy of the
open file (#975), clones only into an application-owned temporary sibling,
validates origin, branch, repository shape, and canonical Vault containment,
writes an application-owned receipt that retains a once-resolved default
branch, and only then installs atomically, so an installed checkout never lacks
its receipt (#322).
Reuse accepts only a receipt-backed matching checkout; unknown, damaged,
mismatched, credential-bearing, or out-of-containment destinations remain
untouched and are rejected. An interrupted acquisition is not unknown: a failed
clone removes its own temporary, and while no `repository` is installed the
next acquisition, under the lease, deletes only the leftover temporaries whose
names this module generates (`repository.acquiring-<id>`, the receipt's
`.acquiring-<id>`; symlinks as links) and clones again (#322). A reused
checkout whose only fault is that no folder is at its Vault subfolder comes back
with `ManagedCheckout::vault_folder_missing` set instead of being refused
(#898); a fresh clone without the subfolder, and a symbolic link that cannot
be shown to stay inside the repository, are still refused. This boundary
neither fetches nor resets, checks out, polls, or pushes.
`NoteHistory` (`note_history.rs`, #300, ADR-29) dates each note in a
Git-backed Vault by the author date of the commit that first added it, following
renames forward across the whole repository, so a note moved into a Vault
subdirectory keeps its date; a delete-then-recreate or a copy is new, and a
shallow clone's graft commit yields `FirstAdd::Unknown` rather than a date.
A note is a file ending `.md` in any case, as the Vault read model counts one
(#637, #675). It
walks once per `HEAD` on a background thread, keeps the result in memory, and
extends it by only the new commits when `HEAD` descends from the cached one
and the cached walk was not shallow. The tree at `HEAD` decides which notes
exist, so a merge that keeps a note one branch deleted keeps its date. The
control block starts a walk when an active Git-backed Vault's runtime is
built, and `VaultControlBlock::history_location` names the repository root
and the Vault's prefix inside it.
`NoteHistory::read` answers `Ready`, `Reading` (after waiting up to the
caller's bound) or `Unavailable`. It is read-only against the repository and
never touches the index, the working tree, or the network. The Vault read
projection (`vault_read.rs`'s `statistics_detail`) is its only consumer.

`reuse_existing_checkout` is `acquire_or_reuse` with the acquisition half
removed and `Ok(None)` in its place (#267): a commit turn must open no network
connection, and cloning is one, so it reuses the checkout a Vault already has
and reports "nothing here yet" rather than creating one. A commit turn refuses a
checkout whose Vault folder is missing as `managed_git_validation_failed`.

`retire_managed_checkout` (#639) sets a managed checkout aside before its
Vault's source identity changes: under a freshly acquired lease (refused as
`managed_git_checkout_busy` while a turn holds it) it reaches the checkout
through `reuse_recorded_checkout`, which validates against what the receipt
says the checkout was cloned from rather than the current definition, commits
pending Vault drift in a Two-way checkout, counts the commits the remote
branch lacks, and `set_aside_checkout` moves the checkout and its receipt
into `vaults/<id>/retired-checkouts/<UTC timestamp>/`. A commit failure moves
nothing, and so does a checkout that no longer validates, which cannot be
committed in: it is refused as `managed_git_validation_failed` (#802), and
moving it by hand is the documented way out. A checkout whose Vault folder is
missing has nothing to commit and moves without a commit, once
`check_checkout_without_vault_folder` finds no unfinished Git operation and no
change outside the folder (#898). Nothing deletes from `retired-checkouts/`, and
`discard_interrupted_acquisition` never touches it. It returns
`RetiredCheckout`, or `None` when no checkout exists yet. A move that fails is
the non-retryable `ManagedCheckoutError::SetAsideFailed`
(`managed_git_set_aside_failed`). Its `note` argument is told the `Route`
before anything moves, and the caller ends the move: `Route::clear_up` once the
edit is saved, or `put_clone_back`, which starts from wherever the move
stopped and refuses rather than overwrite a checkout that appeared since
(#1073).
`config::author_defaults` reads the instance-wide commit identity from a
settings snapshot for the executor's turns and for this.

`ManagedSyncConfig`, `ManagedSyncMode`, `ManagedSyncOutcome`,
`ManagedSyncError`, and `synchronize_managed_checkout` form the next shared-core
managed-checkout graph boundary. A caller that holds the checkout lease and
serializes Vault writes supplies the already validated repository and contained
Vault root, plus that Vault's `&WriteLedger`: a Two-way commit takes the
pending batch at the moment it is certain to commit and builds its message
from it (#249), restoring the batch if the commit itself fails, while
Pull-only never commits and leaves the ledger alone. Pull-only refuses and preserves any local work or local-only
history, then only fast-forwards a clean checkout. Two-way commits Vault-subtree
work before every tree-changing graph operation, refuses unrelated repository
work, fast-forwards remote-only advancement, creates a merge commit for clean
divergence, and never pushes after conflict. A merge is worked out in memory
(`merge_result_tree`) and its tree then comes to disk the way a fast-forward
does (`move_branch`), so one that conflicts writes nothing: no conflict markers and none of the `C.md~HEAD` copies libgit2 writes beside a
rename conflict, which a later turn could not tell from notes (#969). While a merge's files are
written the repository holds MERGE_HEAD, so a process killed then, or a write
that fails half way, leaves an unfinished merge for a person, and the next turn
commits none of its half-written notes. When a folder that cannot be
opened stops libgit2's walk of the whole tree, the checkout is tried again with
the changed paths alone (`check_out`). It uses
safe checkout transitions only and rejects outside-Vault dirt rather than
overwriting it. A non-fast-forward push
retries only through one bounded fetch-integrate-push graph replay before
returning a redacted push-race error. A push the remote accepts but refuses to
apply (a protected branch, a refusing hook) is read ref by ref through
libgit2's `push_update_reference` callback and fails the turn as
`ManagedSyncError::PushRejected` (`managed_git_push_rejected`, not retryable)
with the remote's one-line reason, instead of passing as synchronized.
`bring_back_vault_folder` runs before that graph when a managed checkout's
Vault folder is missing (#898): it fetches and integrates, never commits drift
or pushes, and succeeds only once the folder is there and validates, so the
graph never sees a checkout without one. A folder that `HEAD` still holds,
deleted on this disk alone, is refused before the fetch. A conflict it meets is
reported as one, and the recovery branch then publishes the commits already
made. `commit_managed_checkout` is the Two-way commit without the graph
(#267): the same `prepare_two_way_worktree` step, and then it stops, with no
fetch, merge or push. It validates through `open_commit_repository`, which
proves the repository shape and Vault containment, and refuses a checkout
that is mid-merge (or any other unfinished Git operation) or whose index
holds conflict entries as `ManagedSyncError::OperationInProgress`
(`managed_git_operation_in_progress`, conflicted paths as detail), leaving it
untouched: committing it would publish conflict markers and drop the merge's
second parent, and it may be an operator's (#323);
`open_validated_repository` is that plus the checked-out branch and the
uniquely selected remote, which only an operation that talks to that remote
needs. Pull-only is refused outright, because such a Vault refuses writes and
must leave a folder its operator dirtied alone.

The uniquely selected managed remote and its push URL must remain the
configured credential-free HTTPS repository identity; unrelated remotes in an
operator-owned `ExistingGit` checkout are outside this boundary and untouched.
Public HTTPS makes no credential callback; supplied credentials are callback
input only and remain redacted. The crate-private `offer_credentials_once`
(`git/mod.rs`) is the one credential callback for every clone, fetch and push:
it offers the token only when the scheme, host and port libgit2 asks for
match the configured repository URL's (reading libgit2's bracketless IPv6
form too), so a redirect to another host gets
none, and at most once per URL, so a rejected token ends the attempt instead
of being replayed (#638). Every fetch, push and clone first calls the
crate-private `bound_network_waits` (`git/mod.rs`), which sets libgit2's
process-wide socket timeouts once: 15 s to connect, 120 s without a byte
moving. A remote that stalls mid-transfer therefore fails the turn as the
retryable `managed_git_remote_unreachable` and releases the Vault's mutation
lock and the one work lane, rather than holding both until restart (#322). This boundary does not acquire, delete,
schedule, poll, persist status, or repair checkouts.

`WriteRecord`, `WriteLedger`, and `build_commit_message` are what makes a
commit say what happened. One Git turn coalesces every Vault write since the
last one, so the record of each write waits in the Vault's ledger in between:
the mutation core appends one `WriteRecord` per successful write, and the two
functions that actually commit — `commit_vault_drift` (Two-way) and
`commit_local` through `run_local_history_git_turn` (Local history) — take the
whole batch and name the commit from it. Title: the first three operations and
the unique file count. Body: one `- ` line per write, with its target, its actor and the
caller's summary (#1044, ADR-62). A
commit whose batch is empty, which is what drift from outside Hatchdoor
produces, keeps the generic `hatchdoor: vault update`. The ledger is bounded
(`WriteLedger::CAPACITY`) because a `Local` Vault has no Git turn to take it.

Since #570 (ADR-49) every `WriteRecord` carries a `WriteOrigin`, built only by `WriteOrigin::web()` or `WriteOrigin::mcp(client_name)`, which cleans the name, and the message ends with a trailer block: one blank line, then one `Hatchdoor-Origin: <value>` line per distinct origin in order of first appearance, with `unknown` last. `unknown` means the commit changes a path no record in the batch accounts for, and a commit from an empty batch carries it alone. To decide that, `WriteLedger::commit_batch` hands the commit path a `PendingBatch` instead of a finished message, and the commit path calls `PendingBatch::message` with the Vault root and the Vault-relative paths `stage_vault_drift` staged. `commit_local` takes its message as a closure over those paths for the same reason. The trailer name and the four values are a permanent, externally visible format, and so is the form of a line.

`WriteActor` (#1044, ADR-62) is the person, by sign-in name, and the agent key by name when an agent wrote, or that key alone for the token of 2.x (`key_alone`, #1051). The mutation core takes both from the caller's `VaultAccess` at the write, so a record holds the names of that moment and nothing rewrites them. Every part of a line and of the title goes through `one_line`, and what stands between quotes is escaped, so no name, file name or summary can add a line.

`ManagedGitOutcome` is what a finished Git or commit turn reports:
`UpToDate`, `Synchronized` (it committed or pushed and left the working tree
as it was) or `Pulled` (it brought the remote's commits into the working
tree). The Vault work executor reads `Pulled` as the one success that rewrote
Markdown under a concurrent Index turn (#549); the scheduler remembers
`Synchronized` and `Pulled` alike as `GitTurnOutcome::Synchronized`.

`ManagedGitTurnConfig`, `ManagedGitOutcome`, `run_managed_git_turn`,
`ManagedGitScheduler`, `GitPollingClock`, `spawn_scheduler_tick`,
`DEFAULT_POLL_INTERVAL`, and `DEFAULT_TICK_INTERVAL` form the per-Vault managed-Git scheduling boundary —
the "later consumer" the two paragraphs above anticipated. `run_managed_git_turn`
is the concrete `acquire_or_reuse`-then-`synchronize_managed_checkout` operation
`VaultWorkKind::Git` executes, with `bring_back_vault_folder` in between when
the Vault folder is missing, which makes a successful turn `Pulled` (#898); it classifies every `ManagedCheckoutError`/
`ManagedSyncError` into a redacted `VaultWorkError{code, message, retryable}`,
`ManagedCheckoutError::AtomicInstallFailed` carries the reason the install
failed rather than discarding it, since the first report of that variant
reached an operator as a bare "install failed" over a filesystem that could
not do `RENAME_NOREPLACE` (#345); the install falls back to check-then-rename
there, as the Vault write layer does (ADR-26). The classification keeps
distinguishing authentication failures (`ManagedCheckoutError::AuthenticationFailed`,
`ManagedSyncError::Authentication`: `git2::ErrorCode::Auth`, which the
credential callback's refusal to offer a token twice produces, or a 403 after
the token went out, both read by `sign_in_rejected`) from other remote
failures. A clone that fetched but found no branch by the
configured name is `ManagedCheckoutError::BranchNotFound`
(`managed_git_branch_not_found`, not retryable, and remote-only for
`is_remote_only_failure`), never a transient remote failure that would
download the repository again on every backoff (#638). A file over
`MAX_OBJECT_BYTES` (`git/mod.rs`, 2 GiB less one byte), which libgit2 refuses
since 1.9.8, is `ManagedCheckoutError::FileTooLarge` or
`ManagedSyncError::FileTooLarge`, both `managed_git_file_too_large`, not
retryable and remote-only (#863). A refused download or merge is recognised by
the library's exact wording in `object_too_large`, and so is a refused push,
whose commits stay local. A fast-forward or merge that would write such a file
is refused by size in `reject_unsafe_checkout` before the checkout starts,
because libgit2 removes old files first. A conflicting merge with such a file
among its changes is reported as an ordinary conflict. A changed file over the limit
inside a Two-way Vault is left out of the commit, by its size on disk, while
everything else commits and synchronizes, and the turn, a commit turn included,
then reports it as `ManagedSyncError::LeftOutTooLarge`, under the same code
(#890). One whose content `HEAD` already holds, renamed or with a new mode, is
committed, since leaving it out would push a deletion. A remote change at the
path of a left-out file stops the turn before anything is written
(`reject_too_large_files_in_the_way`). Every status read of a turn goes through
`read_changes` in `src/git/changes.rs`, which settles by its size alone that a
file outgrew the limit when its index entry records no size, and reads a file of
4 GiB or more itself when it looks changed: libgit2 hashes the wrong number of
bytes of one, and fails the whole status or calls the file changed. The entry of
one that turns out unchanged is written back, so it is read once (#969).
`managed_git_file_too_large` is remote-only except for a left-out file, which
the executor tells by its message (`is_left_out_too_large_message`), so that
report clears at the next sync or commit turn that finds no such file. Every left-out error of a
Two-way turn is marked `VaultWorkError::after_completing_the_rest`, which the Vault work
executor reads. The files are
affected paths when known, and absent when a download was refused. Status paths are read
as bytes (`status_bytes_in_vault`): a changed file inside the Vault whose name
is not valid UTF-8 is left out of the commit while everything else commits
and synchronizes, and the turn then reports it, escaped by `escaped_path`, as
`ManagedSyncError::UnsupportedFileNames` (`managed_git_unsupported_file_names`)
or, for Local history, `GitError::UnsupportedFileNames`
(`existing_git_local_history_unsupported_file_names`), both non-retryable with
the files as affected paths (#638). Two more kinds are left out the same way
(#969): a file or folder that cannot be opened (`LeftOutUnreadable`,
`managed_git_unreadable_files`, or `existing_git_local_history_unreadable_files`),
which `HEAD` keeps as it was, and a folder Git takes for a repository of its own
(`LeftOutRepository`, `managed_git_nested_repository`, or
`existing_git_local_history_nested_repository`). The second also covers an
ordinary folder with files where `HEAD` has a submodule, which no status
mentions (`not_seen_by_git`). A turn names one kind, in the order too large,
unreadable, repository, undecodable. Until such files are dealt with every
commit turn ends in that error, so the commit cooldown spaces automatic
commits five minutes apart. It takes a `&ManagedCheckoutLease` rather than
acquiring its own (issue #95): the process-lifetime ownership boundary the checkout
lease documents is held by the caller across every turn for a Vault, not
reacquired and dropped within each one. `ManagedGitScheduler` is one
process-wide instance — mirroring the coordinator's single-worker design, it
adds no per-Vault execution lane — that decides *when* to request a Vault's
next Git turn: that Vault's own configured `poll_interval_secs` (issue #97's
reopening finding 2 — previously one `poll_interval` shared by the whole
scheduler; `DEFAULT_POLL_INTERVAL`, 24h, is now only the fallback default a
Vault's registry record defaults to, mirrored by
`vault_registry::DEFAULT_MANAGED_GIT_POLL_INTERVAL_SECS`) after a success or
any non-retryable failure (including authentication, which never backs off —
it waits for a configuration change, a manual `sync_now`/`retry_now`, a
restart, or the normal schedule), or bounded exponential backoff after a
retryable (transient) failure. `activate(vault_id, poll_interval)` registers a
newly tracked Vault one poll interval after its last remembered
interval-arming turn — immediately when nothing is remembered, or when that
deadline has already passed. For an already-tracked Vault it updates the
stored interval in place and, when the new interval brings that same
deadline forward, re-arms the pending attempt to it: an operator shortens an
interval *for* the next check, so a Vault sitting on a long armed deadline
must not serve the whole of it out before the edit is visible. Only forward
— a lengthened interval leaves the nearer deadline where it is — and never
over a live backoff: a transient failure's backoff is not on the poll
interval at all, so re-deriving it from the last interval-arming turn would
discard the throttle on a remote that is currently failing. A held checkout
lease is untouched either way; it is not a condition on the re-arm. The
interval is clamped to `MAX_POLL_INTERVAL` on the way in, so no deadline this
module arms can overflow — `poll_interval_secs` has a registry minimum but no
maximum, and `record_outcome` arms under the `entries` lock, where a panic
would poison the scheduler for every Vault in the process.
`sync_now`/`retry_now` take the same `poll_interval`
so a manual control before a Vault's first turn still registers it correctly.
`tick()` skips a Vault whose Git turn is already active or already has a
pending rerun queued (via `VaultWorkCoordinator::has_work`) rather than
calling `request` unconditionally (issue #97's reopening finding 1): a Git
turn can outlast `DEFAULT_TICK_INTERVAL`, and requesting for an
already-active Vault would otherwise pre-queue a zero-delay rerun that fires
the instant that turn completes, before its outcome's backoff is armed —
defeating backoff on every retryable failure. This skip is scoped to
`tick()`'s own automatic due-check; `sync_now`/`retry_now` still coalesce a
manual request into the turn's one guaranteed rerun exactly as before.
`spawn_scheduler_tick` drives it on
`DEFAULT_TICK_INTERVAL`. `ManagedGitScheduler` also holds each active Vault's
`ManagedCheckoutLease` for that Vault's entire activation lifetime in this
process, through its crate-private `take_or_acquire_checkout_lease`/
`keep_checkout_lease` pair: the former returns an already-held lease or
acquires a fresh one, the latter hands a lease back after a turn so it stays
held (and its OS-level lock stays exclusive to this process) across turns
instead of being released at the end of each one. `deactivate` drops any held
lease, releasing the lock immediately for retirement, disable, disconnect, or
restart-reuse by a later process.

`with_state_store` is the production constructor: it gives the scheduler a
`vault_runtime_state::VaultRuntimeStateStore`, which is what makes a poll
interval survive a restart. Each Vault's record is read once at `activate`
time and refreshed by `record_outcome` after every interval-arming outcome —
a success or a non-retryable failure, never a transient failure, whose
backoff stays process-local because a restart cannot verify the condition it
was throttling and should retry at once. What is remembered is the *last
turn*, never a computed deadline, so an interval edited while Hatchdoor is
down takes effect on the next start rather than serving out the interval that
was in force when the record was written. The wall clock is consulted only to
derive that first deadline; the countdown itself is held as an `Instant`, so a
host clock moving mid-process cannot disturb it, and a stored stamp in the
future is treated as unknown rather than delaying a Vault by the skew. A
store failure is logged and dropped — the turn already happened, and
forgetting it costs one extra turn after the next restart. A transient failure
is not recorded and drops the record before it, so a restart or a resume
retries at once instead of reporting an older healthy sync (#968).
`forget_persisted_state` prunes a Vault that has left the collection, called
by the collection lifecycle for a disconnect (never for a disable, which
keeps its schedule), and by Vault collection management once a Vault's
identity change (#802), or a change of Git mode the remembered turn does not
survive (#968, `remembers_a_failure`), is saved. The lifecycle also
calls it for an enabled Vault whose mode change starts its Git status over.
`polling_clock(vault_id)` returns the
`GitPollingClock { last_checked_at, next_attempt_at }` a status read
renders, and `remembered_turn(vault_id)` returns the whole remembered record;
both come from memory, so listing the collection never touches the file.
The collection lifecycle uses `remembered_turn` at activation to republish
the Git status the previous process reached — guarded on the `Pending` a
fresh process publishes, so an in-process edit keeps the live status
`reconcile` preserved through `prior_git`. Without it a restart would report
nothing wrong about a failing Vault until its next scheduled turn, which is a
whole poll interval now that a restart no longer forces one.
`without_durable_state` is the store-less constructor — every Vault due
immediately, every schedule lost with the process — named so that a call site
cannot opt out of remembering without saying so; it exists for tests and for
composition roots with nowhere durable to write.

`DEFAULT_TICK_INTERVAL` is a *sampling* interval, not a schedule: a deadline
can only be observed at its resolution, so a compile-time assertion holds it
to at most half of `BACKOFF_BASE`. At one sample per backoff base every
"30 second" retry would land at 60, collapsing `BACKOFF_BASE` into
`BACKOFF_MAX`; the assertion turns lowering either constant without the other
into a build failure rather than a silently degraded retry.

`run_local_history_git_turn` is an `ExistingGit` + `VaultGitMode::LocalHistory`
Vault's counterpart to `run_managed_git_turn`: given the Vault's registered
`repository_path`, its already-resolved path and commit identity, it builds its
own placeholder `GitMode::Local` `GitConfig` and calls `validate_local_repo`
then `commit_local`, committing only the contained Vault subtree of the
repository at `repository_path`, never one found by searching upward from it
(#678), and never contacting a remote. It classifies every `GitError` into a
redacted `VaultWorkError`, mirroring the legacy single-Vault task's transient
split (`Remote`/`Other` retry; validation, conflict, and dirty-tree do not).
Its client-facing message is fixed per code rather than `GitError`'s text,
which carries absolute host paths; the full error goes to the log (#323).
Every Git error message that reaches a Vault's status is path-free, including
`existing_git_branch_unresolved` and `ManagedCheckoutError::AtomicInstallFailed`
reasons.
Unlike managed-Git Vaults, an `ExistingGit` Local-history Vault is never
registered with `ManagedGitScheduler`. Before #267 that left it with exactly
one turn per process, the `Pending`-triggered one at activation, so every
note written afterwards sat uncommitted until a restart. It now receives a
`VaultWorkKind::Commit` turn from the watcher on every change (and that
activation turn is a `Commit` too), which is the whole of its Git behaviour;
it still has no remote and still never polls one.

`run_managed_git_commit_turn` and `run_existing_git_commit_turn` are the
commit-only counterparts of the two remote-sync turns above, and what
`VaultWorkKind::Commit` executes (#267). Both refuse any mode but `TwoWay`
with the non-retryable `vault_commit_mode_does_not_commit`; Local history's
commit turn is `run_local_history_git_turn`, unchanged. The managed one takes
the same `&ManagedCheckoutLease` a sync turn takes but reaches the checkout
through `reuse_existing_checkout`, so a Vault whose first clone has not landed
reports `UpToDate` instead of cloning; it carries no credentials, because
there is nothing to authenticate against. The existing-checkout one takes
neither a `repository_url` nor a `branch` and leaves both blank in its
`ManagedSyncConfig`, because `commit_managed_checkout` reads neither. That is
what lets an `ExistingGit` Vault with no configured branch commit without
resolving one. Neither reaches `ManagedGitScheduler`: a commit is not a check
of the remote and must not move the schedule that governs one.

`publish_recovery_branch` (`managed_sync.rs`, ADR-30) pushes a Two-way
checkout's local head to `recovery_branch_name(branch, vault_id)`,
`hatchdoor-recovery/<branch>/<vault id>`, after committing pending drift the
way a sync does. It goes through `push_refspec`, the one non-forcing push the
configured-branch `push` also uses, and renames its failures:
a non-fast-forward is `RecoveryDiverged` (someone added to the branch) and a
refused ref is `RecoveryRejected` with the sanitized remote reason. It never
names the configured branch as a push destination and never deletes a ref.
`run_managed_recovery_turn` (reusing the existing checkout, with credentials)
and `run_existing_git_recovery_turn` (resolving an unconfigured branch like the
remote turn) wrap it, returning a `RecoveryResult` whose `RecoveryFailure`
carries the branch when it was known. `CONFLICT_CODE` is the one Git status
code a publish is admitted from.

`CommitCooldown`, `DEFAULT_COMMIT_COOLDOWN` (5 minutes),
`COMMIT_COOLDOWN_TICK_INTERVAL`, and `spawn_commit_cooldown_tick`
(`commit_cooldown.rs`) are what stops a standing commit failure becoming one
failed turn per save. Every way a commit can fail is non-retryable and needs a
human, so a failed commit turn `arm`s the Vault's window and the
watcher-forwarding path stops being `admit`ted for its duration; a successful
commit or a manual one `clear`s it. Changes arriving while suppressed are not
dropped. They coalesce into one deferred request the tick issues once the
window elapses, which is what lets a Vault resume committing on its own after
the operator fixes the cause. State is process-local and disposable: nothing
about a suppression window is worth surviving a restart.

`source_commits` and `source_syncs_remote` (`mod.rs`) answer "does this Vault
make local commits" and "does it have a remote to sync with" from a
`VaultSource` alone. Deliberately separate from
`VaultSource::managed_git_poll_interval`, whose meaning ("does this Vault poll
a remote") is unchanged: the watcher uses the first to decide whether a change
is worth a commit turn, `vault_management` uses it to decide which manual
operation to admit, and `collection_capabilities` publishes both as the
`commit`/`sync` Vault capabilities the settings Git console labels its action
from.

`run_existing_git_remote_turn` is an `ExistingGit` + `VaultGitMode::PullOnly`/
`TwoWay` Vault's counterpart to `run_managed_git_turn` (issue #96's reopening
defect 1): it builds a `ManagedSyncConfig` directly from the Vault's
already-existing `repository_path`/resolved Vault path and calls
`synchronize_managed_checkout` against it — no `ManagedCheckoutLease`
acquisition: that machinery exists specifically for Hatchdoor-managed clones
into Hatchdoor-owned state directories tracked via a receipt file, and an
`ExistingGit` checkout is the operator's own pre-existing directory with
nothing to clone or track, the same reasoning that already applied to
`run_local_history_git_turn`. When the registry's `branch` is unconfigured
(`ExistingGit`, unlike `ManagedGit`, has no receipt-file-persisted resolved
branch and the registry does not require one for `PullOnly`/`TwoWay`), it
falls back to whatever branch is currently checked out at `repository_path`,
extending `validate_local_repo`'s Local-history "follows whatever branch the
operator has checked out" policy to the remote-sync target. It classifies
every `ManagedSyncError` through the same `classify_sync_error` table
`run_managed_git_turn` uses, now also carrying `DirtyWorkingCopy`/`Conflict`'s
affected paths and `LocalCommits`' count outward as structured
`VaultWorkErrorDetail` (issue #132), bounded and published as
`vault_runtime::VaultRuntimeErrorDetail` on `VaultRuntimeError`. Unlike
Local-history, an `ExistingGit` Vault in `PullOnly`/`TwoWay` mode *is*
registered with `ManagedGitScheduler` (issue #132) — it has a remote to poll
on a schedule, unlike Local-history's commit-only-on-local-drift turn.
For both managed and existing checkouts, `ManagedSyncConfig.repository_url` is
the remote identity: synchronization requires exactly one fetch remote whose
URL equals it, and uses that remote name for fetch, tracking refs, merge labels,
and push. Only that selected remote and its optional push URL are constrained to
the same credential-free HTTPS identity; unrelated operator-owned remotes in an
`ExistingGit` checkout are ignored and never contacted.

**Consumed dependencies:** local Git repository through `git2`, Instance state's `clean_client_name` for the client name in a `WriteOrigin` (#570) and `is_invisible_format` for a line (#1044), the live
configuration snapshot for startup parsing, and the registry's shared
credential-free HTTPS URL validator, `VaultId` identity, and the crate-private
`https_credentials` accessor (managed-Git turns only; never exposed further).

**Consumers:** server startup, write adapters, status handlers/tools,
and `AppState`.
`ManagedGitScheduler`/`run_managed_git_turn` are consumed by the Vault work
executor (`src/vault_executor.rs::dispatch_git_turn`) and by runtime
composition (`reconcile_and_reconstruct`, which activates/deactivates a
managed-Git Vault's schedule alongside its coordinator admission). `dispatch_git_turn_with`
obtains the Vault's checkout lease via
`ManagedGitScheduler::take_or_acquire_checkout_lease` before `spawn_blocking`,
passes it into the injected turn (`run_managed_git_turn` in production), and
hands it back with `keep_checkout_lease` once the turn completes, so the
lease survives across turns without being borrowed across the
`spawn_blocking` boundary — and by
`src/server.rs`, which
owns the one global dispatch loop driving `VaultWorkWorker::next_turn` — the
worker/scheduler-tick construction and dispatch this module map previously
noted as missing. `run_local_history_git_turn` is likewise consumed by `plan_git_turn`'s
`ExistingGit` + `VaultGitMode::LocalHistory` arm, off the async runtime via
`spawn_blocking`, publishing through the same
`publish_managed_git_turn_outcome` a managed-Git turn uses; that Vault is
never registered with `ManagedGitScheduler`, so this arm is its whole
Git-turn responsibility. `run_existing_git_remote_turn` is consumed the same
way by `plan_git_turn`'s `ExistingGit` + `VaultGitMode::PullOnly`/`TwoWay` arm
(issue #96's reopening defect 1): no checkout lease, but the same
`VaultControlBlock::acquire_mutation_for_git_turn` hold across `spawn_blocking` that the
`ManagedGit` arm also takes (defect 2), and publication through the same
`publish_managed_git_turn_outcome`.
`VaultWorkKind::Commit` is consumed by the Vault work executor's
`dispatch_commit_turn`/`plan_commit_turn`, which resolve the Vault's source
and mode to one of the three commit operations, run it through the same
lease/mutation-lock/`spawn_blocking` shell (`run_planned_turn`) a Git turn
uses, and publish through `finish_commit_turn`, which unlike
`finish_git_turn` feeds no scheduler and queues no Index turn, because the
watcher change that asked for the commit already asked for the reindex. It is
requested by `src/server.rs`'s watcher forwarding (commit first, index second,
so a commit never waits out a multi-minute rebuild), by
`reconcile_and_reconstruct`'s activation gate for a Git-capable source the
scheduler does not track, by `vault_management`'s manual sync/retry on a Vault
with no remote, and by `spawn_commit_cooldown_tick`.
`VaultWorkKind::Index` is consumed by the Vault work executor's
`dispatch_vault_index_turn`, which publishes only that Vault's disposable
snapshot and reports its per-Vault search outcome; `Repair` remains an explicit
non-retryable "not yet implemented" `VaultWorkError` so a Vault's shared FIFO
position is not blocked ahead of its Git turn.

**Coordination paths:** `src/app_state.rs`, `src/server.rs`,
`src/vault_executor.rs`, `src/vault_runtime.rs`, `src/vault_registry.rs` (crate-private
`https_credentials` accessor), `src/vault_runtime_state.rs` (the durable
per-Vault Git-turn record `ManagedGitScheduler` reads at activation and
writes after each interval-arming turn), `src/vault_management.rs` (which
renders `polling_clock` as a Vault summary's `last_checked_at`/
`next_attempt_at`), `src/settings.rs`, HTTP/MCP write
adapters, configuration, frontend settings UI, and vault watcher Git
exclusions.

**Invariants:** optional and debounced; a commit turn never opens a network
connection, whatever the Vault's mode; writes do not block on sync, except
while a managed-Git or `ExistingGit` remote-sync turn, or a Two-way commit
turn, is in flight for that Vault, see below; task replacement drains
before another task can start;
local mode never contacts a remote; Local history commits only into the
Vault's registered repository folder, never into a repository found by
searching upward (#678); remote mode never force-checks out over
uncommitted manual vault edits (ADR-10), ignored files included: a
fast-forward or merge that would write over a file `HEAD` does not track
(a note in an ignored path, or one inside an ignored folder) stops first as
`ManagedSyncError::Conflict` naming those files, and both checkouts set
libgit2's don't-overwrite-ignored flag besides (#623). A merge is checked
against its in-memory result; the files of a submodule `HEAD` already has,
paths reached through a symbolic link, and a name a case-insensitive disk
only matches by case are never counted. A remote change inside a folder that
cannot be opened, or that holds a repository of its own, stops the turn before
anything is written, as `DirtyWorkingCopy` naming that folder (#969).
Managed acquisition never writes credentials to URLs, Git configuration,
reads, logs, errors, or status, and never offers them to any origin but the
configured remote's; it never deletes, overwrites, or silently adopts a checkout destination. The
managed-Git scheduler adds no persisted queue, priority, or second execution
lane (ADR-13); a Git turn's returned failure always completes that Vault's
turn so the shared worker is released for the next Vault. A `ManagedGit` or
`ExistingGit` `PullOnly`/`TwoWay` Git turn holds `VaultControlBlock::acquire_mutation_for_git_turn`
for its whole blocking duration (issue #96's reopening defect 2), so it can
never race a foreground Markdown write's own hold of the same lock — this is
the exception to "writes do not block on sync" above, scoped to exactly the
Vault whose turn is running; this is coarser than the legacy single-Vault
task's fine-grained per-phase locking (which releases across network-only
fetch/push), a deliberate trade favoring a small, low-risk diff over matching
that finer discipline. What an operator staged is never committed, and it
stays staged across every turn, Two-way or Local history (issue #96's reopening
defect 3). A commit takes the working tree's version,
and the staged one stays in the index on disk: `refresh_index` writes only
the paths `HEAD` moved on from there, passes over a staged path and one that
would take its place, and leaves every other entry as it was (#864). A
Two-way turn that takes in the remote's changes (`integrate`) takes the staged
paths out of the index first, since libgit2 refuses to merge over them, and puts
them back once the changes are in or a conflict was found. A path the remote
changed too keeps its staged version, as that one exists nowhere else and the
merged one is in `HEAD`. Until they are back they exist in memory only, so a
process killed in that instant loses them. What is staged is read by `staging`,
which compares the index with the commit entry by entry, because libgit2's diff
leaves out a new file marked `assume-unchanged`. A path announced with `git add
-N` has nothing staged and gives way to the committed version. An index write
waits up to two seconds for another Git process's lock and then starts from what
that process wrote (#894). A
commit is built in the repository's shared index, in memory, and no status read
reloads it from disk meanwhile, so a path another process stages during a turn
is not in the commit (#896). Just before a commit, a fast-forward or a merge moves
`HEAD`, the file `HATCHDOOR_INDEX_BASE` in the repository's own Git folder
notes the tree the index is level with but for an operator's staging, and it
goes once the index on disk has followed. It stays when the index could not be written, or the process died
after `HEAD` moved. A process that dies while a fast-forward still writes files leaves
those reading as local changes. Opening the repository for a turn then
brings up every path that still equals that tree (`catch_up_index`). Any other
difference from `HEAD` is an operator's staging, so staging a path's old
version again while the file is there is undone. `catch_up_index` does not wait
for a lock. It brings the index up in memory all the same, so what was left
behind never reads as a local change. A turn that commits beside a lock that
stays reports a failure, and the next one with nothing to commit or take in
pushes the commit. After a download the repository is opened and checked again
(`reopen_after_fetch`), since an operator may have changed anything meanwhile,
their own merge included. With remote changes to take in, that waits up to two
seconds for a lock first, and stops before it touches a file when the lock
stays. A lock that first arrives between that and a merge stops the sync too,
with nothing touched. Taking in remote changes first checks that the branch can
move (`branch_can_move`), and writes nothing when it cannot. When a lock
arrives while either writes, which libgit2 finds out at the end, the
branch moves all the same and the index follows later (#896). Both
modes stage a changed path through `stage_path`, which goes by what is on disk
at the path itself: an ordinary folder there means
the tracked file is gone unless it is the folder of a submodule, a symbolic link is committed as a link whatever it
leads to, a named pipe counts as nothing, and a file reached only through a link
above the path is not there, so nothing outside the Vault is read in. Only a
path that is proved missing is committed as removed: libgit2 passes over a folder
it cannot open and calls every tracked file in it deleted (#969). A merge
that would hold a file and a folder of one name is reported as a conflict from
memory and never written out: libgit2 would leave an extra
file, or miss the conflict and replace one side
(#895). Both modes'
commits also leave out every path whose index entry carries Git's
`skip-worktree` flag, missing from disk or edited, and every path that would
take its place (`touches_any`): `seed_index` reads the flags before it fills
the index from `HEAD` and carries them over, so `HEAD` keeps those files and the flag survives the turn. A remote change
to one that is on disk stops the sync as `Conflict` naming it, as does any remote
change while one is staged as new and in no commit (#893). A remote change to one
that is missing from disk, by fast-forward or merge, goes into `HEAD` and the
index and leaves the file off the disk with its flag (`hidden_files_changed`,
#969). A Two-way turn
refuses a change outside the Vault, staged ones included, before it commits:
what `git status` shows there. A `skip-worktree` file missing from disk is no
change in any mode, though libgit2 reports it as deleted. A `.gitignore` hidden
that way still keeps new files out (`drop_ignored_by_hidden_files`). While a file
with ignore rules cannot be read, no new file under it and no removal is
committed, and the turn names it (`closed_ignore_file`). libgit2 takes both for no
rules at all (#969).

A clone in a home folder (#1041, ADR-60 decision 7, `home_clone.rs`) stands in the Vault
list as an existing checkout from the moment it is asked for. `prepare` makes an empty
repository there with the mark `hatchdoor-to-download` in its `.git`, and the first Git
turn downloads into it, goes on where an interrupted download stopped, and takes the mark
away. Every turn after that is an existing checkout's. `discard` takes away only what
`prepare` and `download` put there. `prepare` writes the mark first and `discard` removes it
last, so that what a stop leaves is never taken for a repository of somebody's own. A Vault's subfolder that is a symbolic link, or goes
through one, is refused before a file is written, and a later commit that makes it one is
refused before it lands. `vault_runtime.rs` asks `is_to_download`. `retire_home_clone` and `put_clone_back` do for it
what they and `retire_managed_checkout` do for a managed checkout whose Git address
changes: the old clone goes to the same `retired-checkouts/` folder in the state folder.

**Validation:** `cargo test git`, `cargo test managed_checkout`, and affected
adapter/server tests. Managed graph changes additionally run `cargo test
managed_sync` against local bare-repository fixtures; scheduling changes run
`cargo test managed_task`, `cargo test vault_runtime_state`, and `cargo test
vault_runtime`.

### HTTP adapters

**Kind:** adapter.

**Owned paths:**

- `src/handlers/mod.rs`
- `src/handlers/api.rs`
- `src/handlers/assets.rs`
- `src/handlers/agent_keys.rs`
- `src/handlers/demo_analytics.rs`
- `src/handlers/diagnostics.rs`
- `src/handlers/docs.rs`
- `src/handlers/downloads.rs`
- `src/handlers/folders.rs`
- `src/handlers/groups.rs`
- `src/handlers/link_preview.rs`
- `src/handlers/own_page.rs`
- `src/handlers/people.rs`
- `src/handlers/people_page.rs`
- `src/handlers/removed_vaults.rs`
- `src/handlers/security.rs`
- `src/handlers/settings.rs`
- `src/handlers/sign_in_service.rs`
- `src/handlers/spa.rs`
- `src/handlers/transfer.rs`
- `src/handlers/vault_collection_reads.rs`
- `src/handlers/vault_content.rs`
- `src/handlers/vault_write.rs`
- `src/handlers/vaults.rs`
- `src/handlers/whats_new.rs`

**Public contract:** handler functions intentionally re-exported by
`src/handlers/mod.rs`; their route, authentication, status, and serialized HTTP
behavior — and nothing else. `demo_analytics.rs` answers
`GET /api/v1/demo/analytics` (ADR-55, #823) with `{"umami": {"script",
"website_id"}}` or `{"umami": null}` from `AppState::demo_analytics`, with
`Cache-Control: no-store`; `server.rs` mounts it in demo mode only, so a
regular install answers that address with a bare `404`. `people.rs` (#1034)
serves `GET /api/v1/session`, `POST /api/v1/setup/check`, `POST
/api/v1/setup`, `POST /api/v1/setup/old-token` (#1050: the web token of 2.x for
the code of a setup link), `POST /api/v1/sign-in` and `POST /api/v1/sign-out`, where
the session (with `old_web_token` while that token serves), the setup and the sign-in name the person by `id`,
`sign_in_name` and `admin`: open routes,
16 KiB a body, `Cache-Control: no-store`, at most four password checks at a
time, and refusals as `{code, error, field?, authenticator?}` with the codes
`wrong_name_or_password`, `authenticator_code_needed`,
`authenticator_setup_needed` (the one that carries `authenticator`: `{key,
address, scan}`), `wrong_authenticator_code` (#1035), `not_set_up`, `setup_link_dead`, `wrong_old_token`, `old_token_dead`, `unusable`,
`people_files_damaged` and `internal_error`. `own_page.rs` (#1036) serves
`GET /api/v1/me` and the changes under it, behind `require_sign_in`, with
refusals of the same shape and the codes `proof_needed`, `wrong_proof`,
`wrong_current_password`, `sign_in_not_found` and `sign_in_ended`
beside those above. `people_page.rs` (#1037) serves `/api/v1/people` and the
changes under it behind `require_sign_in`, and the open routes `POST
/api/v1/invite/check` and `POST /api/v1/invite`, and `POST /api/v1/reset/check`,
`/api/v1/reset/prove` and `/api/v1/reset` (#1038), with the codes `not_an_admin`,
`not_yourself`, `last_admin`, `person_not_found`, `not_joined`, `already_joined`,
`sign_in_name_taken`, `sign_in_name_used`, `sign_in_name_changed`,
`invite_link_dead`, `reset_link_dead` and `reset_proof_needed`. `groups.rs` (#1040) serves
the changes under `/api/v1/groups`, with the codes `group_not_found` and
`group_name_taken` beside those; `/api/v1/people` lists the groups. `security.rs` (#1046)
serves `/api/v1/security` and what is under it to admins alone, with how the request itself
arrived (`arrival`) and the rows of the settings the page changes; those are saved at
`/api/settings`. `sign_in_service.rs` (#1047) serves the open routes under
`/api/v1/sign-in-service`, the two under `/api/v1/me/sign-in-service`, what connects, changes and
disconnects a service at `/api/v1/security/sign-in-service`, and `POST /auth/signed-out` (#1049), the
one the service itself calls, with `service_is_only_way_in` and `service_changed_meanwhile` as the new
codes (`people_page.rs` serves `POST /api/v1/people/{person_id}/sign-in-service/remove`); the return address it gives the service is the `Origin` of
the page that asks, with `/auth/callback`, which `server.rs` answers with the web app. The HTTP API
reference in the manual lists every route. `server.rs` leaves all six out on a demo with nobody picked. With a demo person their reads answer through `src/demo_answers.rs`, and `security.rs` also serves `/api/v1/security/demo`, whom visitors look around as (#1052). The one non-handler seam this module used to export
for the MCP `get_attachment` tool (#176) went with #188: attachment resolution,
the servable-extension allow-list, the content-type table, and the size bound
now belong to the read core (`src/vault_read/assets.rs`), which applies
`VaultReadCore`'s browse-surface gating to them, so both surfaces refuse the
same paths. What `assets.rs` keeps is this route's own wire shaping: an SVG
is sandboxed and sent as a download, and so is `application/json`, the type
of an Obsidian canvas, which Hatchdoor does not draw (#579, ADR-53). The
tree route is the one caller that asks the read core for each folder's
canvases (`TreeScope::include_files`).
`transfer.rs` redeems transfer links (ADR-27, ADR-32) on
`/api/v1/vaults/{vault_id}/transfers/{*path}`: `GET` downloads through
`vault_scoped_asset_handler` with the `McpAssetRead` ceiling after spending the
transport's tool budget, and `POST` uploads through the mutation core's
`import_attachment` with the upload route's own multipart form, read by the
shared `vault_write::read_upload_form`; the form's optional
`target_relative_path` must equal the link's path once spelled by
`transfer_link::link_path`. A `.md` target
(`is_note_upload_target`) is redeemed with `redeem_note_upload` and written
through the core's `upload_note` instead, answering the note-write shape
(`vault_write::note_write_response`); the part's declared content type is
ignored. The upload is written with the origin `WriteOrigin::mcp` of the client name the redeemed link remembered (#570, ADR-49). Both re-read the live configuration per
request: MCP disabled refuses every link (`mcp_disabled`), write mode off every
upload (`mcp_write_disabled`), and a link that does not verify is `403` with
`transfer_link_invalid`, `transfer_link_expired`, or `transfer_link_spent`. The
routes sit outside the key and sign-in guards. The upload routes ask for both switches again once
an agent's file is in, since a large one takes a while.
`folders.rs` serves `GET /api/v1/folders?path=` over the folder listing on the
blocking pool, behind a sign-in and refused with
`403 demo_read_only` in demo mode; its refusals are `400 folder_outside_root`,
`404 folder_not_found` and `422 folder_unreadable` (ADR-41). The same route
takes `POST` (#494, ADR-44) with `{parent, name}`, unknown fields refused, and
answers `201` with the new `FolderEntry`; its refusals are `400
folder_name_invalid`, `400 folder_outside_root`, `404 folder_mount_not_found`,
`404 folder_parent_not_found`, `409 folder_name_taken`, `409
folder_inside_vault`, `422 folder_not_writable` and `503
folder_vaults_unknown`, under the same
sign-in gate and demo refusal.
`whats_new.rs` serves `GET /api/v1/whats-new` (ADR-42) behind a sign-in
and refused with `403 demo_read_only` in demo mode,
because it names the running version (ADR-38 decision 6). It answers
`no-store` JSON: `version` (`config::version_string`), `previous_version`,
`fresh_install` (true only while the instance runs the version it was freshly
installed on) and `releases`, every section of the bundled What's new page
up to and including the running version, newest first (#582: the browser
picks the ones newer than the version it last showed), each with
`version`, `date` and `highlights` (`text`, `action_needed`, `link` with
`label`, `page` and `heading`). It also owns the page's format,
`parse_releases`: `## v<version> - <YYYY-MM-DD>` sections, newest first, of 3
to 6 one-line items, action-needed items (`**Action needed:**`) first, each
ending in at most one link into the manual. `the_bundled_page_parses` keeps a
malformed page from shipping; `scripts/release-common.mjs` drafts and checks
the same shape at release time. `PAGE` (`whats-new`, re-exported as
`WHATS_NEW_PAGE`) is the page's name, which the MCP instructions cite. The
standing instructions also cite `guides/how-to-work-in-a-vault-as-an-agent`,
the agent guide, to read before a first write (#568);
`server_instructions_point_to_the_agent_guide_before_the_first_write` checks
that `docs_bundle::page` resolves it and that *Connect your agent*'s example
skill names the same page, and `server_instructions_fit_what_claude_code_keeps`
keeps the instructions plus the version line within 2,000 characters (#480).
`settings.rs` maps the additive `/api/settings` document, which `src/settings.rs` makes since #1043: effective
value/provenance/lock/class/kind metadata, a `choice`-kind value (#698,
`HATCHDOOR_NOTE_WIDTH`) always sent as one of its `CHOICES`, lower-cased, a
value that is none of them as the first, and a save of anything else refused
with a field error, a `switch`-kind value always sent
as `"true"` or `"false"` by `is_truthy` on the resolved value (#581), and
partial PATCH saves returning the full refreshed document, plus the read-only `last_agent` (#426) and
`update_check` (#425, `update_check::status` read from the instance state file
beside the registry) fields, and the read-only `usage_report` (#477,
`usage_report::status`: whether the report is on, the install ID while it is,
the exact report as text, and since #478 the time of the last report sent),
and `external_search_model` (#829, `ModelSetup::external_report`) only when
one is set. A save reconciles `AppState::usage_report`
before it answers, so the response to the save that turns the report on
already carries the new install ID. A save that changes either agent switch
(`HATCHDOOR_MCP_ENABLED`, `HATCHDOOR_MCP_WRITE_ENABLED`), the second-step rule, the trusted
proxy or "HTTPS only" (#1046) asks People and access for the
admin's proof first (`proof` in the body, ADR-59 decision 7) and saves nothing without
it. The ordinary settings document never exposes secret
values. A save whose consequence needs consent (a reindex, initializing local
history, or downgrading away from remote versioning) is refused with `409` and
a machine-readable `confirmation_required` consequence — the server is the
authority, and sends no prose; the page owns the words and resends with a
`confirm` list. `reindex` is the only consequence: #183 retired `git_init` and
`git_downgrade` with the instance-wide Versioning console that explained them,
and #185 removed the repository work they described, so a `HATCHDOOR_GIT_*`
save now only persists a value. Saves persist before rebuilding. A confirmed indexing-setting save requests one Index turn per
active Vault through the shared work coordinator
(`app_state::request_collection_reindex`), never the legacy instance-wide
rebuild: each Vault reports its own rebuild (`stale` with `index_turn`
`running` when it was already searchable, `indexing` when it was not) and keeps serving
reads from its previous snapshot until its new one is published, and a
disabled Vault has no active runtime so it is not queued.
A save that flips one of the two agent switches broadcasts
`AppState::mcp_tools_changed`, as does a key that is changed or cancelled, a person who is
removed and somebody who becomes an admin or stops being one. A subscribed MCP session then ends with its key, or tells its agent to list the
tools again when that agent's own list changed; a
layer-marker change does not, because no tool schema is derived from it.
Every save takes one path: the legacy versioning-task lifecycle branch (stop
the task, preflight the repository, respawn) went with the task itself in
#185. `HATCHDOOR_GIT_SYNC_ENABLED`, `_REMOTE`, `_BRANCH`, `_HTTPS_USERNAME`,
`_HTTPS_TOKEN`, `_DEBOUNCE_SECONDS`, and `HATCHDOOR_EXCLUDE` remain in the
document although #427 removed the import that consumed them, so `GET` keeps
its shape. Nothing reads them: a save of any of them is refused with `400` and a field error naming it as
retired, checked before every other rule so no value is stored and no
reindex queued (`runtime_config::RETIRED_SETTINGS`, #644), and the
registry's startup step purges them from stored settings.
`HATCHDOOR_GIT_AUTHOR_NAME`/`_EMAIL` remain
the commit-identity fallback the collection lane's Git turns read per turn, so
a change to them still reaches the next turn without a restart.

`removed_vaults.rs` (#1041) serves what an admin does about a Vault as a whole, over the
same core and with the same shapes as `vaults.rs`: `PUT /api/v1/vaults/{vault_id}/owner`,
`GET /api/v1/removed-vaults`, `DELETE /api/v1/removed-vaults/{vault_id}`, and `POST` on
`bring-back` and `delete-files` under it. No MCP tool has any of the five.

`vaults.rs` is the HTTP adapter over **Vault collection management**: it owns
the `/api/v1/vaults` routes — discovery, collection management (create/edit/
enable/disable/disconnect), sharing (`PUT` and `DELETE` on
`/api/v1/vaults/{vault_id}/access/{person_id}`, #1039, and on `access/groups/{group_id}`,
#1040), manual Git sync/retry,
one-Vault Index refresh, and the collection-wide SSE event stream — and nothing else. Since #187 each route parses its own path, query,
and body, calls `vault_management::VaultCollectionManagement` once, and maps
the typed response or the structured `VaultOperationError` onto a status code
and a JSON body. The registry commit, the runtime reconciliation, the
authenticated and demo projections, the
credential-replacement Git retry, and the recovery action all live in that
core, shared with the MCP management tools, which no longer proxy these
handlers.

This is the first `/api/v1` surface, and it carries no instance-wide readiness
gate: discovery and creating the first Vault stay reachable at zero enabled
Vaults, and discovery reports an explicit `recovery` object rather than erroring
when the persisted registry itself needs operator recovery. Every response uses
the shared `VaultApiError{code, message, vault_id?, retryable}` shape — the
adapter spelling of the core's `VaultOperationError` — and reuses
`vault_registry::VaultSource`/`VaultGitMode` directly on the wire rather than
duplicating them.

The status mapping is the whole of this adapter's error contract, asserted
directly by `every_management_error_code_keeps_its_historical_status`:
`invalid_vault_id`/`invalid_vault_definition` are
`400`; `vault_not_found` is `404`; the registry-state conflicts
(`duplicate_vault_name`, `vault_path_overlap`, the two identity-change
refusals, `registry_revision_conflict`, `vault_disabled`,
`capability_unavailable`) are `409`; `vault_path_outside_mount` is `403`,
declared only because every core code is, since no route asks the core for
that rule (ADR-54); `vault_access_too_low`, `not_an_admin` and
`vault_folder_needs_admin` (#1039) are `403` too, the refusals about home folders and about
moving or deleting a folder (#1041) are in the manual's HTTP API reference, and a refusal about the person a
Vault is shared with has the words of `people/refusals.rs` and the status of `handlers/people.rs`.
`agent_key_ended` is `409`, or `401` where the ended token of 2.x is presented (#1051), and
`people_files_damaged` is `503`, as they are there;
`vault_registry_recovery_required` and
`vault_unavailable` are `503`; and
`internal_error`/`registry_revision_exhausted` are `500`. On top of that the
adapter adds the two statuses the core does not model: `201` for a creation and
`202` for admitted background work. `internal_error` is logged and sanitized by
the core, so nothing here re-reports it.

Discovery and the event stream are pure reads and stay reachable in demo mode
(#109: demo mode publishes every enabled Vault in the instance as a public
read-only collection while nobody is picked, and what the demo person reads
otherwise). Collection
management, manual Git sync/retry, and one-Vault Index refresh are
Vault-control operations. In demo mode `src/server.rs` puts
`refuse_changes_on_a_demo` around every route, which goes by the method and calls this file's
`demo_read_only_response` to refuse with a shared `403 demo_read_only`
`VaultApiError` before any registry mutation runs, rather than being absent.
That refusal body and the SSE stream's `Event` framing are the two things that
stay here because they are transport with no MCP counterpart; the stream's
underlying revision channel is obtained from the core's `subscribe_revisions`
rather than from the runtime directly.

`vault_content.rs` owns exact Vault-scoped content reads and their contained
resources, mounted in the same `/api/v1/vaults/{vault_id}/...` router group as
`vaults.rs` and sharing its demo-mode/auth posture, `VaultApiError` (including
its `new`/`respond` constructors, widened to `pub(crate)`), and
rejection-mapping helpers (`parse_vault_id`, `json_rejection_response`,
`query_rejection_response`, `internal_error_response`, widened to
`pub(crate)` for this reuse): `GET .../notes/{slug}`, `GET
.../notes/{slug}/links`, `GET .../notes/{slug}/download`, `GET
.../notes/{slug}/saved-queries` (#275: the Note's saved queries evaluated now,
in the projection envelope; its definitions come from the authoritative
Markdown and its rows from the published snapshot, so its participant state
reports the rows' freshness), `GET .../resolve`,
`POST .../resolve-batch` (whose request additionally takes optional
`asset_targets` and `note_path`, answered by an `asset_results` array of
`{target, path}`, `path` null when nothing matched, and optional
`note_link_targets`, Markdown note-link destinations as written, answered by
a `note_link_results` array shaped like `results` and resolved by path from
`note_path`'s folder (ADR-28) — both additive, so a client resolving
wikilinks only sees exactly what it saw before, and the batch cap counts all
three target lists), `GET .../assets/{*path}` (serving both embedded
assets and imported attachments, which share one containment rule; mounted
outside `vaults_v1`'s sign-in-only gate, under
`require_sign_in_or_reading_key`, so `get_attachment`'s advertised
`download_url` is fetchable with an agent key), and `GET
.../stats/detail` (#137's rich per-Vault statistics report). Every route but
the last always inspects the requested Vault's authoritative Markdown
directory through `VaultReadCore`, never the disposable cache; `stats/detail`
is the sole exception, reading the same published snapshot the collection
`{scope}/stats` route reads (word/mtime/size data `VaultReadCore`'s
authoritative-index path does not carry), so it can briefly lag a write the
way collection reads do, unlike every other route here. Exact reads run all blocking
filesystem/index work off the async runtime via the read core's `VaultReads`
handle (one trip per request, not one per batch entry or per path-resolution
step), and are gated per-request by that Vault's own
`vault_not_found`/`vault_disabled`/`vault_unavailable` status rather than any
single-configured-Vault readiness gate. Since #188 asset resolution is the
core's (`VaultReadCore::contained_asset`); what is left in `assets.rs` is this
route's own wire shaping — the success response's headers and the HTTP status
each `AssetPathError` carries — and `downloads.rs` still owns export and
download-response building (`build_note_export`, `download_response`);
`build_note_export` bundles only the assets its caller admits, and the
download route admits by the read core's `AssetSurface`. It finds and repoints
the note's file links through the write layer's `relink_note_files`, over the
index `NoteDownload` carries (#908), and packs pictures and PDFs only.

`vault_collection_reads.rs` owns one-or-all collection reads and search:
`GET /api/v1/vaults/{scope}/tree`, `.../recent`, `.../stats`, `.../graph`, and
`.../search`, mounted in the same router group and sharing the same
demo-mode/auth posture, `VaultApiError` shape, and `query_rejection_response`/
`vault_read_error_response` (the latter widened to `pub(crate)` in
`vault_content.rs` and extended with `invalid_search_query`/
`invalid_layer_selection` (`400`) and `search_unavailable` (`503`) arms for
reuse here) rather than duplicating them. `{scope}` reuses the path segment
name `vault_id` for router-tree consistency with every sibling route in this
group, parsed by the core's `VaultScope::parse` into either a Vault ID or
`VaultScope::All`; anything else is the structured `invalid_scope` error
(`400`). Since #188 that parser, the `layers` grammar, and the limit/per-note
clamps live in the core so the MCP tools apply exactly the same ones, the
recent list's upper bound apart (#850, below). This file is a thin adapter with no collection-read domain logic of
its own: `tree`/`stats`/`graph` return `vault_read.rs`'s existing
`VaultReadCore::{trees, statistics, graphs}` projections unchanged (grouped
per Vault); `recent` returns `recent_notes` (flattened across Vaults, with the `total` it
was cut from, and `web_recent_limit`'s absence of an upper bound, #850);
`search` returns `search::vault_scoped::VaultSearchCore::search_judged`'s projection
(flattened, one global ranking). `search`'s `layers` query parameter is a
comma-separated token list parsed by `BrowseSurface::layer_selection`
into a `LayerSelection` applied identically to every participant — unlike
`search::LayerSelection::parse` (built for the single-Vault MCP surface, where
an unrecognized token degrades to the default surface), it does not consult
any one Vault's known-layer catalog while parsing, since a name valid in one
Vault and absent from another is expected, not an error; only a name absent
from *every* usable participant is (`VaultSearchCore::search`'s own
`invalid_layer_selection` check).

`vault_write.rs` owns exactly-one-Vault Markdown mutations, attachment
upload, and write-capabilities discovery, retiring the entire legacy unscoped
application API in the same change (#101): `POST .../notes`, `PUT
.../notes/{slug}`, `PATCH .../notes/{slug}/rename|move|move-rename|archive`,
`DELETE .../notes/{slug}`, `POST .../undo-delete` (#848: `{trashed_path}`, the note-write response),
`POST .../attachments` (mounted separately from the
rest of this group so it can also accept an agent key, mirroring
the retired `/api/attachment` route), and `GET .../write-capabilities`, whose
payload is `{vault_id, enabled, atomic_compare_and_swap, atomic_swap_warning_index, warnings}`. The
`atomic_compare_and_swap` field and one matching `warnings` sentence say that
this Vault's filesystem saves without the atomic swap (ADR-26, #345); that
sentence is this surface's own wording.
`atomic_swap_warning_index` identifies that sentence by its zero-based position
in `warnings`, or is null when absent (#834). Since
#186 every one of those routes has ADR-19's shape: it parses its path
and body, calls `VaultMutationCore` once, and maps the typed outcome or the
structured `VaultOperationError` onto a status code — including this surface's
own sanitizing of a `write_failed` message into the generic internal error,
and its own operator-facing `warnings` on the capabilities route. No route here
holds gating, locking, index-build, entry-lookup, marker or noise refusal,
archive-prefix, or write-error-translation logic; each of those steps has
exactly one implementation, in `vault_mutation.rs`, shared with the MCP write
tools. Archive prefix and attachment size limit stay instance-wide settings
(issue #62), read via `AppState::runtime_snapshot`/`runtime_archive_prefix`/
`runtime_mcp_config`. A mutation response omits `git_sync_warning`: the
managed-Git scheduler has no debounced-on-write hook, unlike the retired
instance-wide sync task, so there is nothing per-write to report that Vault
discovery does not already expose. `vaults.rs` owns the
additive authenticated `POST /api/v1/vaults/{vault_id}/refresh` control: it
requires one enabled Vault with usable local Markdown, asks
`VaultWorkCoordinator` for `VaultWorkKind::Index`, and returns its immediate
`202 VaultScheduleResponse` acknowledgement (`queued` or `coalesced`) without
waiting for a snapshot build. It uses the shared `VaultApiError` conventions
for malformed IDs, missing/disabled Vaults, unavailable local capability, and
coordinator rejection; the migration guide documents external clients. The
legacy unscoped refresh and all-Vault refresh remain absent. `diagnostics`
remains retired because it needs new per-Vault cache-query domain methods.

Every route here is a content mutation, attachment upload, or write-capability
discovery. In demo mode `refuse_changes_on_a_demo` in `src/server.rs`, which goes by
the method, answers each change with
`vaults.rs`'s shared `403 demo_read_only` error before any mutation runs,
unlike `vault_content.rs`'s exact reads and `vault_collection_reads.rs`'s
one-or-all reads, which are pure reads and stay reachable in demo mode.

The attachment upload is the one route that still reads its own body:
`vault_write.rs` binds one live configuration snapshot *before* consuming any
multipart field and reads each field incrementally against its fail-closed
byte limit, so lowering the limit takes effect on the next request rather than
after the bytes are already buffered; an invalid pinned upload limit never
falls back to a larger default. That streaming discipline has to stay where
the bytes arrive, so the core exposes the import primitive over already-decoded
bytes rather than over a stream. A `WriteError` carrying recovery guidance
reaches the client as `write_recovery_required` rather than collapsing into
the sanitized generic internal error. `vault_content.rs` bounds Vault asset
and generated note-download responses so these convenience endpoints are not
unbounded transfer buffers; an over-limit asset or export receives the shared
`VaultApiError` shape and `413 Payload Too Large`.

`spa.rs` serves the built app: `spa_index_handler` answers the app's own routes
with `200`, `spa_note_handler` answers the note address
`/v/{vault_id}/n/{slug}`, and `spa_not_found_handler` is the static directory's fallback
(#302), so an address no route or built file matches still loads the app with a
`404` status and the app renders its not-found state. Paths under
`SPA_RESERVED_PREFIXES` (`/api/`, `/vault-assets/`, `/docs/`, `/llms.txt`,
`/cdn-cgi/`, and anything starting `/health`) keep a bare `404`. The
`/cdn-cgi/` exclusion lets Cloudflare handle its own sign-in return (#798).
That list mirrors the path prefixes in the service worker's
`NAVIGATION_DENYLIST` in `frontend/vite.config.ts`, and a test in `spa.rs`
fails if the two drift. The list's one query pattern, the sign-in marker
(#812), reserves no path and is left out of that comparison.
`needs_https_page` is a fourth, for `src/door.rs` alone: the built page with the
words of the plain-HTTP refusal in a `<noscript>` (#1045). Outside demo mode
the first three return the built `index.html` byte for byte. In
demo mode they write a link preview (#512, ADR-47) in place of its `<title>`:
`link_preview.rs` builds the tags, the
general wording, and a note's description (its `description` property, else its
opening prose reduced to plain text, cut to 200 characters), and escapes every
value. Only `spa_note_handler` reads a note, through
`VaultReadCore::{exact_note, exact_note_frontmatter}` on the demo browse
surface, so any note that read refuses previews as the general wording.
The `<title>` wording has a second copy in the web app,
`frontend/src/app/pageTitle.ts` (#514), which takes the tab over once the page
loads: change the two together.
The opening prose skips comments by `strip_comments`, the rule the note page's
`hideComments` (`frontend/src/lib/noteComments.ts`, #573) follows outside code
and math; a test reads the shared `frontend/src/lib/noteComments.cases.json`,
so a change to either side's rule fails it.
`og:url` and `og:image` are built on `HATCHDOOR_PUBLIC_URL` alone and are left
out when it is empty; no request header is read. The picture is
`frontend/public/link-preview.png`. `docs.rs` (#422, ADR-38) exports
`docs_router`, the public manual routes `GET /docs/<page>.md`,
`/docs/index.md`, `/docs/deploy.md` (the agent deploy page), `/docs/search?q=`
(JSON `results` of `name`, `title`, `excerpt`; `q` cut to 200 characters) and
`/llms.txt`, mounted outside every auth layer and in demo mode. Wikilinks
become links relative to the address asked for; an unknown page is a
plain-text `404`. A private page (`private: true` in its frontmatter) answers
only somebody who is signed in, `401` otherwise, and is left out of the
index, search and its links' destinations for anyone else and out of
`llms.txt` always.

**Consumed dependencies:** `AppState`, HTTP wire types, vault reads,
`vault/write`, Search, cache queries, Git status, auth (`docs.rs` and
`people.rs` use `auth::actor_of` to tell who a caller is), People and access
(`people.rs` only),
the Bundled manual (`docs.rs` only), `chunk::normalize::strip_frontmatter`
(`link_preview.rs` only), `mcp::config::parse_public_url` (`settings.rs` and
`spa.rs`), `vault_management::parse_vault_id` (the Vault-scoped handlers and
`spa.rs`), and — for `vaults.rs`
only — the Vault collection registry's mutation/load operations,
`VaultCollectionRuntime::{snapshot, reconcile_and_reconstruct,
subscribe_revisions}`, `VaultWorkCoordinator`, and
`ManagedGitScheduler::{sync_now, retry_now}` and `VaultWorkCoordinator::request`
via `AppState::{vault_work, managed_git}`. `vault_content.rs` is the first HTTP consumer of
Vault-qualified read projections (`vault_read.rs`'s `VaultReadCore`, including
its `vault_directory` accessor); `vault_collection_reads.rs` is the first HTTP
consumer of that core's collection-read projections and of
`search::vault_scoped::VaultSearchCore`. `vault_write.rs` consumes the
Vault-qualified mutation core (`vault_mutation.rs`) and nothing else on the
write side: every `vault/write` primitive, `VaultControlBlock` lock, and
`VaultReadCore` gate it used to reach for directly now reaches it through that
core.

**Consumers:** route construction in `src/server.rs`; the MCP boundary's
`get_attachment` read tool, through the asset seam named in the public contract
above.

**Coordination paths:** `src/server.rs`, `src/api_types.rs`, frontend clients,
and whichever domain a handler adapts.

**Invariants:** handlers stay thin. Write handlers never touch the vault
filesystem directly (ADR-03). Static and vault asset behavior must retain auth
and path containment. `docs.rs` reads the Bundled manual and nothing else: no
Vault, registry, settings or token value reaches its responses
(`public_manual_routes_answer_without_a_token_and_reveal_nothing_of_the_instance`). `spa.rs` returns the built page unchanged outside demo mode
(`outside_demo_mode_the_page_is_the_built_file_byte_for_byte`), and in demo
mode names nothing the unauthenticated note read refuses
(`demo_preview_names_nothing_the_demo_read_refuses`), builds no address from a
request header, and writes no value into the page unescaped (ADR-47). `vaults.rs` never returns HTTPS credentials, only
`credential_configured` (ADR-01/registry invariant); disconnect deletes no
files, checkouts, Git history, or credentials outside the registry record.

**Validation:** `cargo test handlers`, router tests, and affected domain tests.

### MCP adapter

**Status:** Implemented per [ADR-17](../../adr/README.md) (#168): rmcp 3.x
(pinned `rmcp = "=3.8.0"`, #621) owns the `/mcp` transport and the advertised
revisions are exactly `2026-07-28` and `2025-11-25`; #170 adds honest
`tools.listChanged` on the modern surface. The remaining Wayfinder children
build on this seam: #171 (layered rate limits) and #172 (release evidence).
#177 adds `batch`: one generic tool that executes a caller-supplied ordered
list of note/attachment operations (`create_note` through `delete_attachment`,
plus every read tool except `list_vaults`) in a single call, dispatching each
item through the exact same `read`/`write` tool functions a standalone call
uses. Vault-management ops and unrecognized op names are rejected up front,
before any item executes; over the asymmetric per-batch caps in
`src/mcp/limits.rs` (`BATCH_MAX_READ_ITEMS` = 50, `BATCH_MAX_WRITE_ITEMS` =
20) the whole call is refused the same way. Execution is best-effort and in
order — one item's failure never stops the rest, and there is no rollback —
with `expected_content_hash` chaining between items in the same call that
share a `(vault_id, slug)`: `mcp/tools/batch.rs` tracks each note's resulting
hash as the batch runs and substitutes it for a later item's own
`expected_content_hash`, so a caller can create or edit a note earlier in the
batch and reference it again later without an intermediate read; a note not
otherwise touched in the batch still validates its `expected_content_hash`
normally. #321 makes the locking behind that chain ordered rather than lazy:
`lock_touched_vaults` pre-scans the write items, sorts the distinct Vault IDs,
and acquires every mutation lock in that one canonical order before the first
item runs, which is what stops two concurrent batches naming two Vaults in
opposite orders deadlocking each other permanently. It also resolves each
Vault's control block for the whole call; a reconcile mid-call — before the
lock is granted or after it is taken — re-resolves and continues only against
a live block sharing the exclusion the call holds (which a definition edit's
replacement does, since #321 — see ADR-25), and is otherwise refused with a
structured error rather than written unlocked. No Git-specific handling exists in the tool: it writes Markdown
files exactly as the standalone tools do, and the existing per-Vault Git
turn (`commit_vault_drift`, `src/git/managed_sync.rs`) already commits
whatever is dirty at that turn in one commit — a batch's writes therefore
land in one commit the same way any burst of individual write calls would,
without changing ADR-10's debounced background-sync semantics. Catalogue
grows 38 → 39, purely additive. #228 adds `refresh_vault`, the eighth Vault
management tool: a write-gated mapping onto the collection management core's
`refresh`, which admits one Vault's next Index turn and returns its
`VaultScheduleResponse` (`queued`, or `coalesced` when a turn for that Vault is
already pending). It exists so a client reading a collection read's `partial:
true` with a `stale` participant can act on it, which `sync_vault` and
`retry_vault` cannot: both are Git controls, and since #267 they refuse
`capability_unavailable` only on a Vault with no Git at all (a `Local`
source), admitting a commit turn on a Vault that has no remote but does keep
history. It is rejected inside
`batch` like every other management tool, and is deliberately *not* in
`is_collection_management_tool`: that exemption keeps discovery and Vault
control reachable while model setup is pending, and an Index turn cannot run
without a configured search model. Catalogue grows 39 → 40, purely additive.
`find_text` (#500, ADR-46) is a text match: `VaultReadCore::find_text` takes a `VaultScope` and a `TextMatchRequest` and returns every Note containing one literal string inside the shared envelope as `TextMatchResponse` (`TextMatchNote`, `TextMatchPlaces`, `TextMatchSnippet` with its `TextMatchPlace`, `TextMatchUnread` with its `TextMatchUnreadReason`). `src/vault_read/text_match.rs` holds the matching. It is the one collection read that opens files: the Notes walked are the published snapshot's rows after `BrowseSurface::restrict`, and each is read at call time from `<vault directory>/<relative_path>.md`, or the case variant of that extension the catalogue lists (`note_file_name`, #637), so the answer is never older than disk while the Note list can be, which the envelope's `stale` participant reports. A Vault whose directory is unreachable is an `unavailable` participant through `try_collection`, never an empty answer. The string is compared lowercased character by character unless `case_sensitive`, and always NFC-composed, in the body, the frontmatter block (`cache::parse::frontmatter_span`'s block with its delimiters) and the Vault-relative path with `.md`. The request's `layers` are selector tokens and an empty list means every layer, which is this operation's default and deliberately not `LayerSelection::default()`; named tokens go through `BrowseSurface::layer_selection`, so a restricted surface clamps them, and a name no readable participant declares is `invalid_layer_selection` by the same rule `search::vault_scoped` applies (restated here rather than shared, since Runtime Search is a consumed dependency). `path_prefix` reuses `query::CompiledCondition::folder`. Notes are ordered by path, Vault, then slug; `limit` clamps to 1..=500 (default 50) and snippets to 0..=3; `total_notes` and `total_occurrences` are counted before the limit. A file is read only when its resolved path is the one the index named, so no symbolic link added since is followed; an occurrence belongs to the place it starts in; a file that is not UTF-8 is matched lossily, and a Note whose file cannot be read is listed in `unread` (at most 50, `total_unread` counts all). An empty string, an over-long one or an empty `path_prefix` is the `invalid_text_match` refusal, compiled before any Vault is resolved. No HTTP route calls it.
#242 adds `rename_tag`, the sixteenth write tool: a mapping onto the mutation
core's `rename_tag`, dispatched under the Vault's mutation lock like every
other write tool, answering a plan or an applied rename in `RenameTagResult`.
It is listed in `WRITE_OPS` so the write gate and the catalogue drift guard
cover it, and in `batch.rs`'s `NOT_BATCHABLE_WRITE_OPS`, which refuses it as a
batch item before anything runs: its all-or-nothing promise cannot hold inside
a best-effort batch. Its refusals reach the caller as structured tool errors
with their own codes. Catalogue grows to 42 across all catalogues, purely
additive. #277 adds `evaluate_saved_query`, the fifteenth read tool and a
`READ_OPS` entry (so `batch` may carry it): a mapping onto
`VaultReadCore::saved_query` answering `EvaluateSavedQueryResult`, the shared
projection envelope around `SavedQueryEvaluation`. Its arguments have no
`scope` by design, so a caller-supplied one is an invalid-params refusal, and
every request that reaches no answer is a structured tool error rather than a
success with zero rows. `get_note` reports the Note's `saved_queries` through
`VaultQualifiedNote` itself, so the adapter adds nothing. Catalogue grows to
43, purely additive. #310 adds `create_upload_link`, the seventeenth write tool
(ADR-27): it asks the mutation core's `check_attachment_import` whether the
target would be refused before any bytes arrive, then mints an upload transfer
link through `AppState::transfer_links`, answering `UploadLinkResult`. It is in
`WRITE_OPS`, so write mode gates it and `batch` may carry it. The adapter now
records the origin each tool call arrived on in `McpConfig::request_origin`,
which transfer links fall back to when `HATCHDOOR_PUBLIC_URL` is unset. Since
#358 (ADR-34) that origin's scheme and host each come from the first element
of `Forwarded`, else `X-Forwarded-Proto`/`X-Forwarded-Host`, else `http` and
`Host`, skipping unusable values; the adapter reads these headers for nothing
else.
`McpConfig::public_url` parses that setting (`parse_public_url`, failing
closed on an invalid pin like the attachment limits) and `link_base` picks
between the two. `tools::transfer_link_signer` is the one place a tool gets its
signing key and base, and refuses with `invalid_params` when there is no base.
Catalogue grows to 44, purely additive. #303 (ADR-32) widens
`create_upload_link` to notes without a new tool: a `.md` target asks the
core's `check_note_upload` instead, and an optional `expected_content_hash`
argument, required with `overwrite` on a `.md` target and refused as invalid
params anywhere else, mints a replacing note link through
`mint_note_replace`. `UploadLinkResult` gains `upload_kind` (`note` or
`attachment`) and the echoed `expected_content_hash`, and its `usage` text
differs by kind. #258 adds `delete_tag`, the
eighteenth write tool, shaped exactly like `rename_tag`: in `WRITE_OPS`, in
`NOT_BATCHABLE_WRITE_OPS`, answering `DeleteTagResult`, with its refusals as
structured tool errors carrying their own codes. Catalogue grows to 45,
purely additive.
ADR-30 adds `publish_recovery_branch`, the ninth Vault management tool: a
write-gated mapping onto the collection management core's `publish_recovery`,
answering `PublishRecoveryBranchResult` (`VaultScheduleResponse`), rejected
inside `batch` like every management tool, and in
`is_collection_management_tool` like `sync_vault`, since publishing needs no
search model. `list_vaults` gains `recovery_branch` and the
`publish_recovery` capability through the shared `VaultSummary`. Catalogue
grows to 46, purely additive. ADR-35 adds `index_turn` to the same summary,
and the `list_vaults` description says what `running` and `waiting` mean;
additive. #421 (ADR-38) adds `read_docs` and `search_docs`, two read-only tools
over the Bundled manual that take no Vault. They are dispatched ahead of the
model-setup gate, answer under read or write
permission alike, and stay out of `READ_OPS` like `list_vaults`, so `batch`
refuses them as items. `read_docs` answers `ReadDocsResult` (the Home page plus
every page's name and title with no argument, one page otherwise) and refuses a
name that matches no page with the structured `docs_page_not_found` error;
`search_docs` answers `SearchDocsResult`. Both instruction variants name them.
Catalogue grows to 48, purely additive. #500 adds `find_text`, the sixteenth read tool and a `READ_OPS` entry (so `batch` may carry it): a mapping onto `VaultReadCore::find_text` answering `FindTextResult`, the shared projection envelope around `TextMatchResponse`, with a hand-written input schema (`find_text_tool_schema`). Every default and bound is the core's. `search_notes`' description gains one sentence sending exact-string questions to it, and nothing else about `search_notes` changes. Catalogue grows to 49, purely additive. #501 gives `search_notes` a `detail` argument (`compact`, the default, or `full`; anything else is the usual invalid-params refusal) and changes its default reply: `SearchNotesResult` is now the projection envelope around `results::SearchNotesData`, an untagged choice between Runtime Search's `CompactSearchResponse` and the unchanged `VaultSearchResponse`, so the advertised `outputSchema` lists both hit shapes and `detail: "full"` serializes byte for byte what the tool returned before. The adapter only chooses the shape; the snippet is Runtime Search's. `batch` reaches the same function, so it follows the same default. This is a behaviour change to a published tool, not an addition: a caller reading `content`, `outbound_links`, `metadata` or `chunk_id` from a hit must pass `detail: "full"`. #423 adds `docs` to a standalone tool
call's structured error when its `code` is one the manual explains
(`docs_pointers.rs` holds that code-to-page table): `{page, heading}`, where
`page` is a name `read_docs` accepts. `handle_tools_call` adds it to the
finished result, so `batch` item errors, `VaultOperationError` and HTTP bodies
never carry it, and errors for other codes, the writes-off `-32602` refusal and
the plain-text setup refusals are unchanged. Additive. #583 extends the same table to `list_vaults`: the Vault-state codes (a folder Hatchdoor cannot open, the managed-Git sync failures) never come back as a tool error, so `docs_pointers::attach_to_vault_listing` adds `docs` to each Vault status error in the result (`activation_error`, `search_error`, `git_error`, `watcher_error`, `recovery_branch.error`) whose code the table lists, and `output_schema_for` describes the optional field on `list_vaults`' `VaultRuntimeError` definition alone. `VaultRuntimeError` itself and the HTTP Vault list keep their shape. A table test refuses a code that is neither in the management or read cores' closed lists or the mutation core's write codes nor spelled by a status producer (`vault_runtime.rs`, `git/managed_task.rs`, `git/sync.rs`). Additive. #502 adds `get_note_outline` and `get_note_section`, the seventeenth and eighteenth read tools and both `READ_OPS` entries (so `batch` may carry them): mappings onto `VaultReadCore::note_outline` and `note_sections`, answering `GetNoteOutlineResult` (`NoteOutline`) and `GetNoteSectionResult` (`NoteSectionsResponse`) with hand-written input schemas. They refuse a malformed `vault_id` and a missing Note exactly as `get_note` does, and every limit and matching rule is the core's: the adapter does not check `headings`, and its schema takes `maxItems` from the core's `MAX_SECTION_HEADINGS`. `get_note`'s description gains one sentence pointing to them, and its reply does not change. Catalogue grows to 51, purely additive. #521 changes `get_note`'s reply and no mapping: `note.metadata`, empty on every note until then, carries the frontmatter the read core now fills, and its `outputSchema` (generated from `Note`) allows `null` there for frontmatter that does not parse. `properties` is an object whenever `metadata` is, where it was always `null`. The description gains one sentence saying so. Behavior-changing for a client that assumed an object.

#575 adds `find_link_problems`, a read-only, one-`vault_id` tool over the shared reader's link findings. Its strict schema takes `kind`, optional `limit` and optional `cursor`; `READ_OPS` and the shared dispatcher make it batchable. `FindLinkProblemsResult` aliases the core's typed projection and generates its output schema. No HTTP route or web interface is added.

The adapter also records the name the calling client sent in `McpConfig::client_name` (#570, ADR-49), `None` when the request carried no client identity, which the SDK reports as its own placeholder name and version. Every write tool builds its `WriteOrigin` from that name, one per call, so each item of a `batch` shares it, and `create_upload_link` passes it to the transfer link it mints.

#598 gives `create_upload_link` an optional `commit_summary` argument, the one every other write tool takes. The tool passes it with the client's name in the `UploadRequest` it mints the link with, and the transfer handler applies it to the upload's write through `VaultMutationCore::with_commit_summary`; it never enters the link. Additive.

#632 closes five gaps in the resource limits and error contract. The concurrency guard a tool call takes now rides its response body (`routes::hold_until_body_ends`) and is released when the body ends or is dropped, because a legacy session answers with an SSE head at once and runs the tool afterwards. A legacy `initialize` is admitted through `limits::SessionRegistry`: at most `INITIALIZES_PER_MINUTE` handshakes per token, `MAX_SESSIONS_PER_TOKEN` live sessions per token and `MAX_SESSIONS` in all, refused with 429 and `Retry-After` like the tool quota. The registry attributes each session ID to its token and is pruned against rmcp's own `LocalSessionManager::sessions` table, and a session no later request has named within `UNCONFIRMED_SESSION_GRACE` is closed through rmcp, at the next handshake or by a sweep every `SESSION_SWEEP_INTERVAL`. A client that hangs up after a legacy call's head returns frees its slot while rmcp's session worker still runs the tool; only the quota bounds that case. `batch` counts the serialized bytes of its items against `BATCH_REPLY_BUDGET`: a base64 `get_attachment` item is capped by what is left and refused with `attachment_too_large_for_base64` before it is read, and any other read whose answer does not fit becomes an item error with the new code `batch_reply_too_large`. A write tool's Vault resolution and lock now run inside the outcome the dispatcher renders, so an unknown, disabled or read-only Vault is a structured tool error with `docs`, no longer a `-32602` error carrying a JSON string; `docs_pointers` gains `vault_not_found`. `McpConfig::base64_limit` is the smaller of `HATCHDOOR_MCP_MAX_BASE64_BYTES` and `config::MAX_REPLY_BASE64_BYTES` (what one reply can carry), and `get_attachment`, `import_attachment`, `get_attachment_import_config` and the write-mode request body limit all use it. Behavior-changing for a client that read the old error shape or relied on a base64 cap above about 5.95 MiB.

#599 lets a `batch` write take its hash from a read earlier in the same call. `batch.rs` keeps a second map, `ReadHashes`, next to the write `HashChain`: a successful `get_note`, `get_note_outline`, `get_note_section` or `get_frontmatter` item (`HASH_READ_OPS`) records `(vault_id, slug) -> content_hash`, after the reply-budget check so a dropped read records nothing. `apply_read_hash` runs after `apply_hash_chain` and substitutes that hash only when a hash-chained op carries the literal `"from_batch"` (`write::FROM_BATCH_HASH`) as `expected_content_hash`; a real hash is never replaced by a read, and a write earlier in the batch still wins. The write core validates the substituted hash as any other, so a note changed since the read is `write_conflict`. `write::dispatch_write_tool` refuses a marker that reaches it unresolved, inside a batch or standalone, with the new structured code `batch_hash_unavailable` before any tool runs. `batch::run_batch` takes a `before_item` callback, a no-op in production, that `tools::batch_with_item_hook` exposes to tests only. Additive: a new accepted value and a new error code; no schema or result shape changes.

#1043 adds the 23 tools of an owner's and an admin's work besides the Vault controls, in `tools/managing.rs`. `level_for` names the level each needs, and `handle_tools_call` refuses a lower key with `vault_access_too_low` before one of them or one of the two Gemma tools runs. What a key may do to one Vault or person the core decides, as it does everything about the nine Vault controls. `edit_vault` takes a source without its folder, since `list_vaults` shows the folder to an admin key only. `crate::server::choose_model` puts the choice of a search model in the activity record, for the web app too. Each tool parses its arguments, calls the core the web app calls as the `Doer` of its `VaultAccess`, and answers an MCP-owned shape or the core's own (`results.rs`). They work before a search model is set up, `batch` refuses them, and `tools/list` shows a key only the tools of its level. No tool makes an admin, deletes files, lists folders or reads the activity record. Catalogue grows to 75, purely additive. #1049 adds `remove_outside_account` to them, at admin. From #1101 `make_agent_key`, `change_agent_key` and `cancel_agent_key` take the caller's own admin as `person_id`, for ordinary keys; arguments, results and codes stay.

**Kind:** adapter/security surface.

**Owned paths:**

- `src/mcp/mod.rs`
- `src/mcp/adapter.rs`
- `src/mcp/auth.rs`
- `src/mcp/config.rs`
- `src/mcp/docs_pointers.rs`
- `src/mcp/protocol.rs`
- `src/mcp/results.rs`
- `src/mcp/routes.rs`
- `src/mcp/subscriptions.rs`
- `src/mcp/limits.rs`
- `src/mcp/tools/mod.rs`
- `src/mcp/tools/managing.rs`
- `src/mcp/tools/read.rs`
- `src/mcp/tools/write.rs`
- `src/mcp/tools/batch.rs`

**Public contract (target):** `/mcp` is Streamable HTTP served through rmcp's
`StreamableHttpService` (GET/SSE + POST + DELETE). Legacy `2025-11-25` traffic
keeps today's POST-only request/response shape and initialize/negotiation flow;
modern clients additionally open GET/SSE streams for server-initiated delivery.
Modern clients are stateless with no initialization handshake: `server/discover`
replaces `initialize`, each request carries per-request `_meta` that must match
the required protocol/capability HTTP headers, and `Mcp-Method`/`Mcp-Name`
validation is enforced. Advertised protocol revisions are exactly `2026-07-28`
and `2025-11-25`; older revisions are not negotiated.
Once #170 lands, the modern surface advertises `tools.listChanged: true`
honestly: modern clients receive tool-list change events via
`subscriptions/listen` backed by the existing `mcp_tools_changed` broadcast,
capped at four live subscriptions per agent key (`subscriptions.rs` owns
the per-key registry) and closed when the key stops, with
acknowledgment, subscription metadata, rmcp SSE keep-alives, and disconnect
cancellation. The legacy handshake keeps advertising `tools.listChanged:
false`, so legacy clients continue reissuing `tools/list`. Layered resource protection (#171) exempts protocol/discovery/
list handling from the tool quota, limits tool calls to 120/minute for each agent key and
concurrency, for all keys together, to eight ordinary / two expensive searches, rejects over-limit
requests with HTTP 429 + `Retry-After`, and is explicitly disableable by
configuration (`HATCHDOOR_MCP_RATE_LIMITS_ENABLED`; `limits.rs` owns the quota
window, the concurrency pools, the legacy session caps (#632), and the POST
classification). A call's concurrency slots are held until its response body
ends, on both protocol revisions. A `batch` is
charged for the searches it carries (`limits::charge`, #327): one quota unit
per `search_notes` item (at least one, at most `BATCH_MAX_READ_ITEMS`), and an
expensive-search slot for its whole dispatch when any item searches, which
keeps its sequential searches inside the two-search cap.
Every `batch` item error carries a string `code` (#327): write mode's per-item
refusal is `mcp_writes_disabled`, an unwritable target path keeps its core code
through `JsonRpcFailure::domain_error`, and any other plain-text failure maps
to a code by JSON-RPC class (`invalid_arguments`, `internal_error`, ...) with
the number kept as `jsonrpc_code`. `get_attachment`'s base64 size refusal is
the structured `attachment_too_large_for_base64` tool error. Every tool response is a typed Rust result structure whose type
generates the `outputSchema` advertised in `tools/list` (#167), for the full
75-tool catalogue.
Internal JSON-RPC failures expose the stable `Internal server error` message
while the adapter logs diagnostics. On an install that existed before 2.8.0,
one opening handshake, `initialize` or `server/discover`, opens its
instructions with `USAGE_REPORT_NOTICE` (`config.rs`) (#479, ADR-45), ahead of
the standing text because a client may cut long instructions short (#480): the
two handlers ask the Usage report module's `take_notice`, never `get_info`,
and a `discover` answer that carries the sentence has `ttlMs` 0 so no client
replays it. An agent on the token of 2.x gets `PeopleAccess::note_for` before all of that, at
every handshake, under the same `ttlMs` (#1051). No tool reads or changes the usage report setting;
`no_tool_definition_mentions_the_usage_report` checks only that no tool
definition names it. `McpConfig`, server instructions, tool
names/schemas/results, and `HatchdoorMcpTransport` (the rmcp-backed transport
with its authorization/body-limit middleware) remain the boundary's public
surface; `adapter.rs` implements rmcp's `ServerHandler` seam over the
dispatcher, and `routes.rs` mounts it.
`list_vaults` exposes the shared redacted
Vault discovery/status/capability and revision shape. `get_tree` is the one
collection read that names more: since #192 it also takes optional `folder`,
`max_depth` and `include_notes`, so it no longer shares the scope-only schema
builder with `get_stats` and `get_graph`, whose schemas are unchanged. It maps
those three onto the read core's `TreeScope` and nothing else; the narrowing
itself, and the `folder_not_found` refusal, belong to the core. It never asks
for a folder's canvases, so its reply and schema carry no `files` (ADR-53);
`get_attachment` fetches a `.canvas` like any other servable file, and the
rename, move and archive tool descriptions say that canvases are repaired
and where a skipped one is named. Every collection read
names `scope` (one Vault ID or `all`); every exact read, Markdown mutation, and
existing-Vault control names `vault_id`. Revisioned registry management calls the
Vault collection management core directly (#187) rather than proxying an HTTP
handler, and answers with the same shared collection shapes HTTP returns;
`create_vault` is the only zero-ID exception because the registry atomically
generates its immutable ID. `create_vault` and `edit_vault` reach the core
through `VaultCollectionManagement::within_vault_mount` (#700, ADR-54), so an
agent can name a local folder only inside `VAULT_PATH`; the refusal,
`vault_path_outside_mount`, carries `docs` pointing at the agent guide's
"Adding or moving a Vault". MCP
returns shared domain failures as structured error tool results. Since #255
such a result signals its failure twice: `isError` on the result object, and
`ok: false` inside the structured payload beside the domain error's own `code`,
`message`, `retryable`, and optional `vault_id`. The two signals are
independent, so a client reading only the structured payload can still tell a
refusal from a success. Reading it that way is what the advertised
`outputSchema` invites, since that schema describes the success shape alone.
`src/mcp/protocol.rs`'s
`tool_structured_error` is the only place that marker is set, and the shared
Vault error type is deliberately not the carrier: it also serialises into HTTP
bodies and into `batch` item `error` values, neither of which changes shape.
No scope-less/default/sole-Vault tool remains reachable.
`get_attachment_import_config` names one Vault and answers under every write
posture, reporting the instance-wide write switch and that Vault's own
mutation capability as separate fields rather than refusing the call.
Typed results live in `src/mcp/results.rs`: each tool's success response is
produced from one Rust structure — MCP-owned shapes there, the read core's own
projections aliased for the Vault reads, and Vault collection management's wire
types for the registry controls — and that same structure generates the tool's
advertised `outputSchema`. Since #188 every read tool serializes that
projection exactly once, straight from the core; the decode-and-re-serialize
round trip through a proxied HTTP response body, and its 2 MiB cap, are gone.
`list_note_attachments` is a read tool on the read catalogue, reachable without
MCP write permission and without the mutation capability, as is
`get_frontmatter` — a body-free tags/aliases/properties projection of one note
served from the same authoritative Markdown read, carrying that note's
`content_hash` beside its other identity fields (#227) so a caller can prepare
a hash-protected write at frontmatter cost rather than reading every body.
`get_attachment` is the
outbound counterpart to `import_attachment`'s inbound flow, addressed by the
same `relative_path` `list_note_attachments` reports: `encoding: "url"` (the
default) returns a download transfer link (ADR-27, #310) on the Vault-scoped
`/transfers/{*path}` route, absolute and carrying its own credential, with
`expires_at`; `encoding: "base64"` inlines the bytes instead,
bounded by the same cap `import_attachment` enforces on the way in,
`McpConfig::base64_limit` (#632). Resolution goes through
`VaultReadCore::contained_asset` (#188), so the Vault gate, containment, the
extension allow-list, the content type, and the browse surface are the same
ones the `/assets/{*path}` route answers on — a demoted or excluded asset is
refused identically on both surfaces, rather than MCP bypassing the surface
policy as it did while it reached into `handlers/assets.rs` directly. The
link's redemption runs through the same asset handler under the same byte
ceiling and tool budget as an MCP-admitted asset read, so it cannot reach an
attachment `get_attachment` would refuse. `get_attachment_import_config`
recommends the transfer link (`create_upload_link`) first, keeps the
multipart route as the `alternative` for clients that hold their key, and `import_attachment` as the base64 fallback, and says that a `.md`
target on the transfer link imports a note, the only method that takes one.
`update_frontmatter` is a
write tool over `vault/write`'s shallow top-level YAML merge primitive
(`update_note_frontmatter`): explicit null deletes a key, unmentioned keys
survive, nested mappings replace wholesale, and the body outside the leading
frontmatter block stays byte-for-byte unchanged. `create_vault` and
`edit_vault` advertise the `VaultSource` and credential contracts as
per-variant schemas rather than opaque objects; `edit_vault` replaces a
definition wholesale, and only its credential patch preserves a stored value
across an edit.

Each MCP request validates its live configuration, token, and Origin before
the body is collected. Read-only MCP accepts only the small ordinary JSON-RPC
request bound; write-enabled requests may use the current base64-attachment
allowance plus bounded JSON framing. Invalid pinned attachment limits fail
closed rather than widening to defaults. JSON-RPC replies are also bounded; an
oversized reply becomes a bounded protocol error rather than an unbounded
response buffer. Blocking work — index builds, snapshot reads, query embedding,
and filesystem reads — runs off the async runtime for every tool, through the
read core's own `VaultReads` offload rather than a per-adapter prologue.

**Consumed dependencies:** `AppState`, the four Vault-qualified cores
(`VaultReadCore`/`VaultReads`, `VaultSearchCore`, the Vault mutation core, and
Vault collection management), People and access (`Doer` and the changes to people, groups and
keys), Instance settings, Vault registry/runtime, model setup, attachment
limits, the live configuration snapshot bound at each request, the Bundled
manual (`docs_bundle::{pages, home, page, search}`) for the two docs tools,
Instance state's `AgentConnectionLog` (`AppState.agent_connections`), fed the
client's name from rmcp's `RequestContext::client_info()` on every
`tools/call` (#426), and the Usage report's `UsageReport`
(`AppState.usage_report`), fed the same call's `clientInfo.name` (#477) and
asked `take_notice` with Instance state's `VersionRecord`
(`AppState.instance_versions`) at each opening handshake (#479). No HTTP
adapter is consumed: since #188 no file under `src/mcp/` imports
`crate::handlers`, and ADR-19's MCP-to-handler proxying debt is retired.

**Coordination paths:** `src/server.rs`, domains exposed as tools, and
documentation describing agent behavior.

**Invariants:** MCP is disabled by default, takes agent keys and no sign-in, validates
Origins, and keeps read-only access credentialed (ADR-09); the wire transport
itself is rmcp-owned rather than hand-implemented, and the advertised revision
set stays narrowed to `2026-07-28` + `2025-11-25` (ADR-17). Per-request security
ordering is preserved across the swap: enabled check →
Origin allowlist → the agent behind the key (`PeopleAccess::agent_behind`) →
protocol-version header. A key that opens nothing is a wrong guess of the address
`src/arrival.rs` gives, and too many of those get `429` with `Retry-After` in
place of the `401` (#1045); a key that works never waits. Every tool gets that agent's `VaultAccess`, and
`tools/list` leaves out what its level can never do.
The bearer credential is parsed by `auth::presented_bearer`, shared with the web
gates, so the scheme name is case-insensitive (#629).
An agent key is accepted by the multipart attachment endpoint only while
MCP *and* MCP write mode are both live-enabled, checked per request; key
changes, write enablement, Origins, and attachment limits apply to the next
request, and attachment authorization never outlives the key.
Recording the last agent keeps only the client's `title` (or `name` when it
has none) and the time, never fails or slows the call (a due save runs on a
blocking task), and the record is never offered back over MCP (#426).

Since #186 every one of the write tools, eighteen since #258, has ADR-19's shape: it
validates its own arguments and then calls the Vault-qualified mutation core
once, mapping the typed outcome or the structured `VaultOperationError` onto a
tool result or a JSON-RPC failure. Two meanings live only here — a target path
this instance will not write (noise-excluded, or the reserved
`.hatchdoor-layer` marker) stays an `invalid_params` error, and an
instance-side failure an internal one whose detail this surface, unlike HTTP,
reports. `vault/write`, the `acquire_mutation` lock, the index build, the slug
lookup, the archive prefix, optimistic concurrency, and the path protections
(ADR-03) are all reached through that core, so both surfaces share one
implementation of each. Every write also runs off the async runtime, because
the core offloads it for every caller; before #184 this surface ran them
inline while HTTP offloaded them. `scoped_vault` gates with the core's own
`ensure_mutable`, and `acquire_mutation` takes the core's lock; the dispatcher
keeps holding that guard itself (`mod.rs` for one tool call, `batch.rs` for a
whole batch call on one Vault) because a batch's critical section is wider
than any single operation. `batch` is a loop over that same per-item dispatch,
with its `expected_content_hash` chaining and its asymmetric read/write caps
unchanged.

Since #188 the read tools have the same shape, in `tools/read.rs`: parse the
arguments, call `VaultReadCore`, `VaultSearchCore`, or Vault collection
management once through the core's offload, and map the typed projection or the
structured failure onto a tool result. `list_note_attachments`,
`get_attachment`, `get_frontmatter`, and `get_attachment_import_config` moved
out of `tools/write.rs` with that change, and the local index build, slug
lookup, and raw asset resolution they kept there are gone.

What stays in this adapter is what only this transport knows: its own argument
names and empty-field wording, the `new_title` path-separator rule, the
`replace_section` mode spelling, the base64 encoding option on
`get_attachment`, and `import_attachment`'s base64 envelope —
whitespace-tolerant, capped on the *encoded* length before it is decoded, with
the core then applying the authoritative check to the decoded bytes.

**Validation:** `cargo test mcp`, vault write tests for mutation changes,
server router tests, and golden wire tests locking both supported revisions'
request/response shapes. Before releases, the conformance run (#166),
`just conformance` since #617, produces mandatory release evidence.

### Evaluation and development binaries

**Kind:** offline tooling; not a runtime feature.

**Owned paths:**

- `src/eval/mod.rs`
- `src/eval/compare_runner.rs`
- `src/eval/hybrid_runner.rs`
- `src/eval/metrics.rs`
- `src/eval/query.rs`
- `src/eval/report.rs`
- `src/eval/rerank_runner.rs`
- `src/bin/eval.rs`
- `src/bin/index_microbench.rs`

**Public contract:** evaluation query JSONL, metrics/report formats, CLI
arguments, and reproducible comparison behavior. Every cache-querying CLI mode
(`run`, `rerank`, `hybrid`, and `compare`) validates the exact stamped
`Embedder::identity()` before querying; an absent or unequal identity requires
a disposable-cache rebuild. Rerank reports preserve heading paths and publish
correct-heading plus category/tier/language slices alongside post-rerank
quality metrics. `index_microbench` validates the active representation stamp
and labels the representation it measures. Both binaries declare
`required-features = ["eval"]`, so every documented invocation carries
`--features eval`.

**Consumed dependencies:** cache, embeddings, chunking, Search, and Reranking,
plus the `eval`-gated candle stack (`candle-core`, FastEmbed's `qwen3` and
`nomic-v2-moe` features, and the version-matched `tokenizers-fe` alias).

**Coordination paths:** `eval/**`, `Cargo.toml`'s `eval` feature and `[[bin]]`
entries, the contributor guide's verification commands, related findings under
`docs/`, and model or chunking code when experiments become runtime decisions.

**Invariants:** hybrid and rerank experiments remain offline unless ADR-05 is
superseded; the harness stays behind the non-default `eval` feature, so no
default, verification, or production build compiles a crate that only the
harness reaches. Crates a production dependency also needs are unaffected:
`fastembed` requires tokenizers 0.22 unconditionally, so that second tokenizers
version stays in the default tree even though Hatchdoor's own edge to it is now
`eval`-only.

**Validation:** `cargo test eval`, binary argument tests, and the relevant eval
command for behavioral changes. Because a default `cargo test --all` skips both
binaries' test targets entirely, the `cargo test --all --features eval` run in
`just check` is what keeps them from rotting.

## Frontend

The frontend currently uses technical-layer directories rather than enforced
feature boundaries. The ownership below assigns each production file to one
capability or marks it shared. Except for Search's TS/TSX façade rule,
boundaries are currently documentation-enforced.

### Public demo page

**Status:** Added by #1052.

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/public-demo/index.ts`
- `frontend/src/features/public-demo/publicDemo.ts`
- `frontend/src/features/public-demo/PublicDemoPage.tsx`
- `frontend/src/features/public-demo/PickDemoPerson.tsx`
- `frontend/src/features/public-demo/WhatVisitorsSee.tsx`
- `frontend/src/features/public-demo/CouldNotRead.tsx`
- `frontend/src/features/public-demo/public-demo.css`

**Public contract:** `PublicDemoPage` and `PickDemoPerson`, the parts `demo` and
`pick-demo-person` of the Security page. `publicDemo.ts` is the one client of
`/api/v1/security/demo`; `features/security/security.ts` sends `/api/v1/security/demo/seen`, because what it settles is in that report. `WhatVisitorsSee.tsx` turns its counts into the two lists,
which follow the person in the form before anything is saved. After a demo the page says when the
server was one, and opening it settles the line on top of Security (#1053).

**Consumers:** `features/security/SecurityPage.tsx`.

**Consumed dependencies:** `api/api.ts`, Settings' `SettingsLine`, form classes and container `settings-main`, Signing
in's proof, buttons and request helpers, `components/HiddenInDemo.tsx`, and the Help
reader's links.

**Invariants:** what the lists promise is what `src/demo_answers.rs` and the people module
do: a change to either changes the words here. The screens follow section 48 of the design
system.

**Coordination paths:** `features/security/SecurityPage.tsx`, `App.css` (which imports the
stylesheet), `src/handlers/security.rs`, `src/vault_management/public_demo.rs`.

**Validation:** `PublicDemo.test.tsx` (against `frontend/src/test/securityServer.ts`) and
full frontend checks.

### Application shell and navigation

**Kind:** composition/shared.

**Owned paths:** none by default.

**Paths:**

- `frontend/src/main.tsx`
- `frontend/src/App.tsx`
- `frontend/src/app/AppErrorBoundary.tsx`
- `frontend/src/app/AppTopbar.tsx`
- `frontend/src/app/ExplorerPane.tsx`
- `frontend/src/app/HomePage.tsx`
- `frontend/src/app/LeaveGuard.tsx`
- `frontend/src/app/pageTitle.ts`
- `frontend/src/app/vaultSlot.tsx`
- `frontend/src/app/vaultSlotLogic.ts`
- `frontend/src/app/vaultAccordion.ts`
- `frontend/src/app/constants.ts`
- `frontend/src/app/demoAnalytics.ts`
- `frontend/src/hooks/useChangedRows.ts`
- `frontend/src/hooks/useIsMobile.ts`
- `frontend/src/hooks/useIsNarrow.ts`
- `frontend/src/hooks/useRunningSave.ts`
- `frontend/src/hooks/useTheme.ts`
- `frontend/src/hooks/useVaultScope.ts`
- `frontend/src/lib/storage.ts`
- `frontend/src/lib/inTurn.ts`
- `frontend/src/lib/visiting.ts`
- `frontend/src/lib/nothingChanges.ts`
- `frontend/src/styles/home.css`

**Contract and responsibility:** `lib/visiting.ts` (#1052) holds whether this page is a
visitor's to a public demo, as `GET /api/v1/session` said last (`noteVisiting`, called by Signing in
alone), and reads which fields a demo left out of an answer (`isHiddenInDemo`). `lib/nothingChanges.ts` (#1053)
is the one sentence a demo says to a change, tells its refusal from others (`isDemoRefusal`), and
carries it to the corner card, which `App.tsx` shows (`sayNothingChanges`, `onNothingChanges`). A change made
with one press calls `sayRefusal` (People and groups, Agent keys UI, Signing in, Vault access UI, Settings and the First-run checklist); a form shows Signing in's `DemoRefusal` instead. `App.tsx`
opens Settings on a demo only for such a visitor. The shell bootstraps React/router/PWA, composes feature
hooks and routes, owns responsive shell state, navigation, persistent shell
preferences, topbar actions, and explorer placement. `main.tsx` mounts the app
under a data router with one catch-all route, because only that kind can hold
a navigation back; `app/LeaveGuard.tsx` (#844) is the one place that does it.
A page with unsaved work renders `LeaveGuard` (Settings for unsaved settings,
the note page for unsaved Source text) and gets the "Save and leave / Leave
without saving / Stay" dialog on any way out, the browser's Back included.
Under a router without that ability, as in the unit tests, `LeaveGuard` renders
nothing. Its `message` and `onSave` are told where the reader is going, for a
page that keeps part of its work on some moves. `aside` hides the dialog while
the page asks its own question about the save. A held move goes through by
itself once the page has nothing left to save. `runningSave` is the answer of a
save the page started itself, kept by `hooks/useRunningSave.ts` while it runs:
the move waits for it, its buttons disabled, and `onSave` is called for "Save
and leave" only (#973). A refused one keeps the page; after one that went
through, the question is about what is still unsaved. When the work is saved
before the question about a held move can be drawn, no question opens and the
move goes with that save (#886). The newest move is the one that goes. Both
saves answer whether they went through; one that did not may answer with a
function instead, what the page does about it, which the guard runs once the
question is closed and only if the move was still held. `LeaveDialog` is the
same question for a page's own way out, and takes neither Escape nor Tab while
its save runs. While it is open the app's shortcuts and a box behind it hear no
key, and of two open questions the one in front has the keyboard (#973). When the question goes, the focus returns to what had it before,
unless something else on the page has taken it (#881). `app/demoAnalytics.ts`
(ADR-55, #823) is the one place the app loads an outside script: `App.tsx`
calls `loadDemoAnalytics` only once discovery says `demo_mode`, and it asks
`/api/v1/demo/analytics` once per page load and adds one deferred Umami
`<script>` when the demo names one. It must stay app-side, not a tag the
server writes into the page, because the service worker answers a returning
visitor with the page it keeps. `app/HomePage.tsx` (#530)
is the landing route with no note open: two lists built from state the shell
already holds for the sidebar (Changed on disk, Recently viewed, each starting
at six rows with the shared `VaultPrefix` and Settings' `formatWhen`), the
scope's name and Vault and note counts (a note count only once every Vault in
scope has reported one), and New note and Search; it replaced the "Select any
note" empty state. Changed on disk grows 25 rows at a time (#850):
`hooks/useChangedRows.ts` holds how far each visit has grown it, per history
entry, so Back finds the length it left and a fresh visit starts at six, and
drops it all when the scope changes or the app is loaded again. `App.tsx` hands the length wanted to
`useVaultTree`, and `HomePage` keeps the rows it shows until that many have
arrived, then focuses the first new one. The sidebar's "and N more" opens Home
through router state (`linkState`), which starts that visit grown, brings the
list into view and wins over the first-run checklist. `App.tsx` reads Settings' `useLayoutSettings` once (#684,
#698), passes its `sidebarSections` as `sections` to both `HomePage` and
`ExplorerPane`, which leave out whichever of the two lists the Layout
settings switch off, in the sidebar, the phone drawer and Home alike, and
passes its `noteWidth` to `NotePage`. `pageName` in `app/pageTitle.ts` names the fixed pages for
the topbar's breadcrumb, and `App.tsx` hands `AppTopbar` a null `activeNote`
off the note route, so Stats, Graph and Settings never read "Notes Explorer"
with a note's actions behind the "…" menu. That menu is about the open note
only: New note and Edit left it for their own buttons, Copy note text and
Download .md file are the utilities' names, and `Escape` closes it. The theme
button opens a three-option menu (System, Light, Dark) through `useTheme`'s
`setTheme`, focusing the current choice and moving with the arrows;
`cycleTheme` stays for callers without a menu. Below 920px both menus are
sheets over the scope sheet's `.scope-sheet-backdrop`, which closes them on
the click rather than the pointerdown, so the tap reaches nothing on the page
(#856). While a sheet, Search, a dialog or one of the two menus is open, at any
width, `topbar.css` isolates `.live-editor`, so CodeMirror's find bar and
tooltips and the keyboard bar stay under it (#888, #972); under Help, which
leaves the note in use beside it, it gives `.live-editor-host` an order below
the top bar's instead. A chosen theme sets the
browser bar from `--bg` in the computed style, in one `theme-color` tag put
in front of the build's two; auto removes it (#648). An item of the "…" menu
hands focus back to the menu's button before it acts, so a dialog it opens
returns focus there on close (#648). `e` opens the editor on the
open note, the key the Edit button shows, unless focus sits in a dialog or
menu, Help is open, or an inline block is open. The Scope zone starts
folded (`SCOPE_ZONE_COLLAPSED_KEY` unset reads folded) and its folded head
shows the compact `N of M` aggregate with the full "answering" sentence as its
name; every other slot says `N of M answering`. The explorer's rail sits in
its footer beside New note and holds destinations only (Stats, Graph,
Settings, and Help below 920px through `onToggleHelp`, since the phone's top
bar has no Help slot); Changed on disk is a folding section of the list
(`CHANGES_COLLAPSED_KEY`, folded unless `"0"`). Below 920px the meta row also
carries an "On this page" chip when the open note has headings
(`tocHeadings`, fed by `NotePage`'s `onHeadingsChange`). The optional
`currentHeading` comes from `onCurrentHeadingChange` and reveals that row
when the sheet opens (#861). The chip opens a sheet
of them in the scope sheet's own shell; a pick navigates to the heading's
fragment, which the note page's own fragment jump follows. Before the tree ever
renders, `main.tsx` calls `lib/writeDrafts.ts`'s `collectLegacyHeldDrafts`
with `claimDrafts` (#1062), and `lib/storage.ts`'s `clearLegacyNoteScopedBrowserState` (#151) once,
synchronously — the one-time post-#137 sweep and browser-state cleanup, so
every component's first render already reflects them regardless of which
route mounts first. `clearLegacyNoteScopedBrowserState` removes Recent
notes, the last note opened, unfolded explorer folders, and explorer scroll
position — state that named a note or folder before Vault qualification and
cannot be trusted to mean the same one after — guarded by the persisted
`LEGACY_BROWSER_STATE_CLEARED_KEY` marker so it never repeats over state a
returning user has legitimately rebuilt since; six Vault-agnostic
preferences (theme, sidebar width, drawer open state, Recent notes'
collapsed state, the touch-edit hint, the stored bearer token) are untouched.
`main.tsx` wraps the router in `app/AppErrorBoundary.tsx` (#339), so a render
that throws degrades to a message and a reload button instead of a blank
page. The boot path's own storage reads cannot be that throw: WebKit throws
`SecurityError` from the `localStorage` accessor when site data is blocked,
so `lib/storage.ts` exports `safeGetItem`/`safeSetItem`/`safeRemoveItem`
(null or no-op on a throw), which `getStoredNumber`, `getStoredString`,
`App.tsx`'s shell preferences, `hooks/useTheme.ts`,
`startup/useStartupStatus.ts` and `NotePage.tsx`'s two preferences all use.
`App.tsx`'s `<Routes>` ends in a `path="*"` catch-all (#339) that renders a
"Page Not Found" `StateBlock` with a "Go to notes" action, so a stale or
pre-#137 link never leaves the note pane empty.
`app/pageTitle.ts` (#514) owns the browser tab title. `pageTitle` maps an
address and the shell's `activeNote` to the wording, `<note title> ·
Hatchdoor` on a note, `Graph`/`Stats`/`Settings · Hatchdoor`, bare
`Hatchdoor` on `"/"` and `Page not found · Hatchdoor` on anything else, and
`usePageTitle`, called once from `App.tsx`, writes it to `document.title`.
`activeNote` outlives the note route and lags a move between notes, so it
counts only while its Vault and slug are the ones the address names: a note
that is loading or failed reads `Hatchdoor`, never the previous note. The
wording is `src/handlers/link_preview.rs`'s for the page a demo instance
serves, apart from an unknown address, which the server leaves as `Hatchdoor`.
`main.tsx` also owns when the app may reload itself for a new service worker
(#330). Registration stays `autoUpdate`, but the reload runs through
`onNeedReload`, and both that and every `registration.update()` ask
`lib/reloadGuard.ts` first, so a nightly build cannot activate and reload
across an unsaved edit. The editor takes the hold; nothing else does. The
update check runs on a one-hour interval and when the tab becomes visible
(not also on `focus`, which fires for the same return), and swallows the
rejection `update()` gives while offline (#332). `vite.config.ts` keeps
everything only a Mermaid or PDF.js dynamic import reaches out of the
install-time precache, found from the bundle graph by `findLazyChunks`, and
caches those chunks CacheFirst on first use instead. Its exported
`NAVIGATION_DENYLIST` lists the navigations the worker leaves to the network
instead of the precached shell: the server's reserved prefixes and the
sign-in marker's query pattern (#812), which `pwaPrecache.test.ts` holds to
`SIGN_IN_MARKER`. Startup keeps the shell cache-first; only a marked
navigation, and those that follow it until the sign-in trip ends, reach the
network. The second half is `frontend/public/sign-in-trip.js` (#814), which
the generated worker loads ahead of Workbox through `importScripts`, under an
address that carries its content hash (`SIGN_IN_TRIP_SCRIPT`), and which stays
out of the precache. It notes each trip by the marker's value, in memory and
in Cache Storage for a worker the browser restarts, and drops it on
`SIGN_IN_END` or after five minutes. An updated worker reads the trips again
when it takes over. `main.tsx` calls `takeSignInMarker` before
the router reads the address, and `AppSession` in `App.tsx` answers a sign-in
proxy's refusal: one trip to the marked address, or the sign-in prompt when
the page is back from a trip that is still refused or an edit holds reloads.
Hatchdoor's own refusal opens the sign-in page and wins over a proxy's. The
manifest's splash
colours are the dark theme's, since the manifest has no light/dark form.
Both those and `index.html`'s two `theme-color` tags come from `--bg` in
`base.css` at build time (`readThemeBackgrounds`, `fillThemeColors`, #648),
and a missing token or placeholder fails the build.
`useVaultScope.ts` owns
the selected Vault scope (state/storage, per #137) and the Vault-less-action
default (`resolvePrimaryVaultId`); the Vault collection itself belongs to the
Vault collection client below (#198). It reads that client to reconcile the
stored scope (#335): once discovery has answered with at least one enabled
Vault and no registry recovery, a scope naming a Vault that is missing,
paused, or `activation: "unavailable"` reads as `all` in the same render, is
written back as `all`, and returns a `ScopeFallbackNotice` that `App.tsx`
shows in the shared notice strip. Every instance (App, Graph, Statistics)
reconciles itself, and the revision stream re-renders them all, so a Vault
paused from Settings, another tab, or an MCP agent is caught on its revision. `app/ExplorerPane.tsx`'s Scope zone (#138) calls
`setScope` on the desktop; `app/AppTopbar.tsx`'s scope row and its bottom
sheet (#145) call it below 920px, where the Scope zone itself does not
render. The breakpoint keeps the two callers mutually exclusive — every other
collection-read and Vault-picking call site only reads the selected scope.
`vaultSlot.tsx`/`vaultSlotLogic.ts` (#139) derive each Vault's trailing
count-or-condition slot and the shared All-Vaults/collapsed-head aggregate
from `VaultSummary`'s status fields alone — no new endpoint. A Vault whose
`index_turn` is `waiting` (ADR-35) shows the still `waiting` word wherever it
would otherwise show indexing, unless it is ready or carries a search error.
A searchable Vault whose own Index turn is `running` reports `stale` with no
error and keeps its count, so a routine reindex changes nothing on screen
(#483). A Vault that is not answering says why in the slot's `sentence`: for a
retryable `vault_path_unavailable` that is this app's wording, one for a folder
that is missing, one for a managed Git Vault never cloned, one while its first clone
runs (`git: "pending"`) and one for a managed Git Vault kept in a subfolder its
repository does not have (#867), which the server's `not_in_checkout` detail
settles whatever the Git status says (#968). `firstDownloadRunning` is the one
answer to whether a first clone is what the Vault waits for; the Vault settings
page's console asks it too. Any other activation error, and a managed Git
Vault kept in no subfolder whose Git is `ready`, gets the server's message
(#845). `readFailureSentence` gives a
failed read of such a Vault the same sentence, for Statistics, the note page and
a Vault's Try again in Settings. It also gives the subfolder sentence to a note
whose Vault is still listed `active` when Git refused the checkout and the whole
folder could not be read: a sync reports that on `git` alone, so the slot says
`sync failed` there. `failedOnMissingFolder` tells both apart from other
failures, `folderMayHaveGone` finds one that may be a folder the server has not
yet noticed is gone, and `vaultBehindFailure` picks the Vault record that
explains a failed read (#867).
`vaultSlotLogic.ts`'s `noteInSyncConflict` is also imported by Note reading's
`NotePage.tsx` (ADR-30) to tell whether the open note is on its Vault's
conflict list; this is a deliberate cross-capability import of one pure
function rather than a duplicated copy of the Git code it checks.
Note counts reach the slot from the
collection client, which reads them at `"all"` scope independently of the
browsing scope and refreshes them on the collection revision. The topbar's `Tree Stale` badge is deleted (#139) with
nothing replacing it; `Offline` is the only condition left there, because it
is about the workspace and not about any one Vault.
`app/vaultAccordion.ts` (#142) is `app/ExplorerPane.tsx`'s per-Vault
accordion under `all`: pure derivation for the landing default (the open
note's own Vault, else the last persisted, else nothing), the unavailable-
Vault unfold gate, the `LAST_UNFOLDED_VAULT_KEY` persistence pair, and the
per-Vault namespacing of the shared `expandedFolders` record the accordion's
folder-open memory needs. After landing, `ExplorerPane` unfolds the Vault of
each note as it opens, once per note, so a Vault folded by hand stays
folded until another note opens, a visit to Settings, Statistics or the graph
included (#847); a note of another Vault opened in a
narrowed scope is unfolded when the scope widens. `vaultFolderUpdate` lifts a Vault tree's folder
update to that whole record, reading the Vault's slice from the record it is
applied to rather than from a render's snapshot (#305). Unfolding a Vault never calls `setScope`, same
invariant as the Scope zone's own narrow-scope call being the only one.

Narrowing the scope to one Vault also moves the reader. `App.tsx`'s
`handleScopeChange` wraps `setScope` at both call sites and, when the reader
is on a note route, navigates to the note that Vault was last left on, or to
`"/"` when that Vault has none remembered. `lib/storage.ts` holds that memory
under `LAST_NOTE_BY_VAULT_KEY` as `vaultId -> slug`, written alongside
`LAST_NOTE_KEY` whenever the open note changes and pruned to the browsing
list whenever discovery settles, for the reason `clearStoredLastNote` exists:
a Vault that is gone or paused only resolves to "Vault definition was not
found". An empty browsing list never triggers that prune, since a broken
registry produces one too and it is not evidence that anything departed.
`LAST_NOTE_KEY` stays the single landing note the `"/"` redirect and the
accordion's landing default read. Four cases move nobody: widening back to
`all`, picking the Vault the address is already in (its note open, loading or
failed, #902), an unchanged pick, and a
pick made anywhere but a note route (Settings, Graph, Statistics, the empty
landing), where the scope is a filter rather than a request to go and read
something; the note route is matched with the router's own `useMatch`, not a
second spelling of the path. A switch that lands on `"/"` clears
`LAST_NOTE_KEY` as it goes: nothing is open any more, so the landing redirect
finds nothing to put back, now or after a reload. A delete, rename, move or
archive in the app drops the old slug from that Vault's entry when the entry
names it (#902). What a switch does not do is
check that a remembered note still exists — a note deleted outside the app is a
not-found page that heals as soon as any note in that Vault is opened, the
same bargain the landing redirect already makes.

The Scope zone renders at zero enabled Vaults too, not only above one
(#150): `All Vaults` holds its place with no rows beneath it, in neutral
ink, rather than disappearing along with the last Vault. It remains absent
at exactly one enabled Vault where narrowing has nothing to offer, except
while first-run startup progress needs its slot. Its
collapsed-head and `All Vaults`-row slots also take an optional
`startupProgress` (`StartupProgress`, exported from this file) that
replaces the ordinary aggregate while the shrunk startup gate reports
`scanning`/`indexing`, reusing the per-Vault "indexing" slot's animated-bar
visual language. `App.tsx`'s `"/"` route similarly branches on genuine zero
Vaults (a neutral `Add a Vault` empty state; the action itself is Settings'
`VaultCreationDialog` (#153) — this route has no room for the flow, so
`ZeroVaultState`'s `onAddVault` navigates to `/settings` with
`{state: {openVaultCreation: true}}` instead, absent entirely in demo mode via
the collection client's `demoMode` — a demo instance's own
description reads "There are no Vaults here right now." in that state (#152),
never the ordinary "Add a Vault…" sentence with nothing left to act on it)
versus a broken start:
The collection client
also exposes `recovery` (the persisted registry file is unreadable), rendered
as the documented error block with a `Try again` action (a plain re-fetch).

A demo with nobody picked is a faithful Hatchdoor with the operator removed, not one
with its controls greyed out (#152): `App.tsx`'s `"/settings"` route renders
`<Navigate to="/" replace>` instead of `SettingsPage` whenever `demoMode` is
true and the page is not a visitor's who looks around as somebody (`lib/visiting.ts`,
#1052; nothing is drawn until the server said which) — silently, like every other withheld operator affordance, rather than
disabled-and-explained — which is what makes Vault management, `Add a
Vault`, Git behaviour/credential controls, `Sync now`, and `Unsaved drafts`
disappear together in one place instead of needing separate gates inside
`features/settings/**` (whose own vault-scoped reads stay reachable at the
API layer per #109, but are never rendered for a demo visitor). The route
first checks `vaultsLoading` (the same guard the `"/"` route already applies
below): `demoMode` starts `false` until Vault discovery's fetch resolves, so
without that guard a demo visitor opening `/settings` directly — a bookmark,
a shared link, a reload on that route — would see `SettingsPage` begin
mounting for one frame before flipping to the redirect. The sidebar footer's
own Settings link (`settingsEnabled`, passed to `app/ExplorerPane.tsx`) takes
the identical guard for the same reason: gating
on `!demoMode` alone would leave that link live and clickable for the whole
discovery fetch, not just one frame, since nothing else in the shell blocks
on `vaultsLoading` the way the `"/"` route's own content does. Everywhere a
Vault's
condition slot renders — the Scope zone, its collapsed head, the mobile
scope row/sheet and its single-Vault condition row (`AppTopbar.tsx`,
#334), the explorer accordion and single-Vault `Notes` head, and each graph
island caption (`GraphPage.tsx`, below) — `vaultSlotLogic.ts`'s
`deriveVaultSlot`/`deriveVaultAggregate`/`describeScopeSlot` take an optional
trailing `demoMode` parameter (default `false`) that clamps every condition
to the amber tier and swaps the Vault's own runtime message for the
instruction-free fallback sentence: nobody browsing a public demo is the one
who would act on an operator diagnostic, and the red tier's bordered ground
is reserved for something the app is not already handling. `VaultSlot`/
`VaultAggregateSlot` (`vaultSlot.tsx`) take the same optional `demoMode` prop
and thread it straight through, as does `App.tsx`'s own `describeScopeSlot`
call for the shell's scope live region. `deriveVaultSlot` reads the
server's Git codes: `managed_git_conflict` is `conflict` and
`managed_git_dirty_working_copy` is `sync stopped`, both error tier; any
other Git failure is `sync failed`, warn tier. No slot word blocks a save
(#372): both conditions halt only commit and sync, so a note in such a Vault
stays editable and saves land on disk.
`noteInSyncConflict` (`vaultSlotLogic.ts`, ADR-30) answers whether an open
note is on the Vault's current `managed_git_conflict` file list, restoring the
`.md` extension and the Vault's repository subfolder that note reads drop;
`NotePage.tsx`'s `SyncConflictNotice` renders a non-blocking notice from it.

`App.tsx` keeps the note pane's position per history entry (#844), as a pixel
and, when the live editor shows the note, as the place `NotePage`'s `placeRef`
reads (#855). On Back and Forward it gives the place back in the frame the
editor appears in and holds it for two seconds while pictures above it load;
without an editor it goes by the pixel. A scroll, tap or key of the reader's
ends it, an address with a heading never starts it, and nothing is remembered
while it runs. An entry stops listening in the commit that leaves it, since the
next note's height scrolls the pane.

**Coordination rule:** feature work may touch `App.tsx` only when the work
packet names the route, callback, shortcut, or state integration. A large prop
surface is a coordination seam, not permission to move feature behavior into
the shell.

**Validation:** the applicable `App.*.test.tsx` (including
`App.changed-notes.test.tsx`, #850, `App.return-to-place.test.tsx`, #855, `App.demo-mode.test.tsx`, #152, `App.demo-startup-boundary.test.tsx`,
#339, and `App.page-title.test.tsx`, #514), `app/pageTitle.test.tsx`,
`app/AppErrorBoundary.test.tsx`, `app/ExplorerPane.test.tsx`,
`app/LeaveGuard.test.tsx`,
`app/AppTopbar.test.tsx`, `app/vaultSlot.test.tsx`, `useVaultScope.test.ts`,
`App.scope-reconcile.test.tsx` (#335),
`vaults/vaultCollection.test.ts`, `useTheme.test.tsx`, storage tests, then full
frontend checks. Service-worker and PWA changes (`main.tsx`, `vite.config.ts`)
also need `pwaPrecache.test.ts` (lazy-chunk precache exclusion and runtime
caching) and the PWA contracts in `clientAuditContracts.test.ts`, plus a
production build to confirm the precache manifest. Layout changes to
the explorer pane need a browser as well as the suite: its zone structure
depends on real cascade behavior that jsdom does not reproduce.

### Vault collection client

**Kind:** feature/shared client.

**Owned paths:**

- `frontend/src/vaults/index.ts`
- `frontend/src/vaults/vaultCollectionStore.ts`
- `frontend/src/vaults/useVaultCollection.ts`
- `frontend/src/vaults/vaultProjection.ts`

**Public contract:** `frontend/src/vaults/index.ts` is the only import path.
It exposes the collection snapshot (`readState`, the derived read state
`loading`/`error`/`empty`/`partial`/`ready`; `vaults`, the enabled browsing
list; `allVaults`, the registry list Vault management renders; `unreadableVaults`,
what an admin manages and cannot read, and `listedForAdmin`, whether the server took
the reader for one (#1039); `demoMode`,
`loading`, `error`, `recovery`, `registryRevision`,
`revision`, `noteCounts`, `noteCountsPartial`), `refresh`,
`fetchRegistryRevision`, `recheckVault` (#867: has the server look at one
Vault's folder now, through `/refresh`, or `/retry` for a managed Git Vault,
whose folder only a sync looks at, then refreshes; sends nothing on a demo or
while a first clone runs), and the demo-aware slot projection (`slotFor`,
`describeScope`).

`readState` (#333) is what a surface branches on to tell a failed read from an
empty collection. `error` means discovery failed and none has ever succeeded;
`empty` means discovery answered with no enabled Vaults (a broken registry is
also `empty`, and `recovery` says which); `partial`
means the list is known but `noteCountsPartial` is set, because the stats read
failed, answered `partial`, or left out an enabled Vault; `ready` means
everything answered. A refresh that fails after a successful discovery keeps
the last known list and sets the `error` field, but `readState` stays `empty`,
`partial` or `ready`. The `"/"` landing route, the Settings Vault index and the
Statistics page render `error` as "Vaults Unavailable" with a Try again that
calls `refresh`. `noteCounts` merges each stats answer into the counts already
held, so a Vault missing from a partial answer keeps its last known count.

**Contract and responsibility:** one module owns everything about the Vault
collection that more than one surface reads (#198): the Vault list, the
per-Vault note counts from `GET /api/v1/vaults/all/stats`, the demo-mode
projection of `app/vaultSlotLogic.ts`'s slot vocabulary, and the
`/api/v1/vaults/events` `vault-collection-revision` stream that invalidates
all three. The store is a module-level singleton behind `useSyncExternalStore`,
not a provider: the first subscriber starts the one collection read and opens
the one SSE subscription the whole app shares, and the last to unmount tears
both down, so no two surfaces can disagree about the same Vault and a Vault
mutation refreshes every surface without any of them refetching. The two
inputs each call site used to decide for itself — which count source applies,
and whether demo mode applies — are decided here; a surface with its own count
for a Vault (the graph's island node count) passes it to `slotFor` as an
override. Per-surface presentation stays in the surfaces: the presentational
slot components (`app/vaultSlot.tsx`, and the aggregate the accordion and note
page render) still take `demoMode` and a note count as props. They apply a
decision rather than making one — the client is where it is made, and the shell
hands it down — so the slot vocabulary stays renderable in isolation and its
own suites keep testing it that way.

`revision` is the collection revision the published state reflects, and it is
`null` — not `0` — until a discovery lands. The two were one sentinel until a
freshly restarted server, genuinely at revision 0, was found to spend its
first real change being read as "nothing known yet". The baseline is seeded
from the discovery response's own `collection_revision`; once known, only the
event stream moves it, which is what keeps a revision counting from zero again
after a restart a change consumers follow rather than one a later discovery
undoes. Seeding matters because the stream reports the server's current
revision the moment it connects rather than a delta, so against a `0` start
that first event always read as an invalidation and every consumer keyed on it
reloaded.

The stream must not die quietly (#646). A browser closes an `EventSource`
for good when a reconnect answers anything but 200, as a reverse proxy's 502
during a restart or a 401 after a sign-in ended does; the store then reopens it
after a backoff of 1 s doubling to 30 s,
and reads the collection again through `apiFetch`, so a 401 reaches the app's
sign-in page, or a sign-in proxy's refusal its sign-in trip (#812). Every reopen after the first, a `visibilitychange` back to
visible and an `online` event also read it again; the last two reopen a
closed stream at once. Collection and count reads are numbered when sent, and
an answer is dropped once a later-sent read of the same kind has published.

A refresh that finds nothing new keeps the previous value's identity, and a
patch that changes nothing publishes nothing. Without that, a note write — which
bumps the collection revision — would hand every consumer a fresh-but-identical
Vault array and relayout the graph. `VaultSettingsDetail` seeds its editable
drafts once per Vault but adopts every genuinely new record for display, so it
cannot describe a Vault the Settings index disagrees with.

**Consumers:** `App.tsx`, `components/NotePage.tsx`, `hooks/useVaultTree.ts`, `hooks/useVaultScope.ts`
(#335, reconciles the persisted browsing scope against the live collection),
`components/graph/GraphPage.tsx`, `components/StatsPage.tsx`,
`features/settings/VaultSettingsIndex.tsx`, and
`features/settings/vaultGitBehavior.ts`.

**Invariants:** disabled Vaults never appear in `vaults` and never participate
in `"all"`; counts are always read at `"all"` scope regardless of the browsing
scope; exactly one `/api/v1/vaults/events` subscription exists per app;
nothing outside this directory fetches `GET /api/v1/vaults` or
`GET /api/v1/vaults/all/stats`. A `readState` of `error` is never an empty
collection: no surface renders it as the zero-Vault state, and no consumer
takes its empty lists as evidence that a stored Vault or last note has left
the collection. A Vault with no `noteCounts` entry has an unknown count, which
every surface renders as the unknown marker, never as `0`. `VaultSettingsDetail`'s
`expected_registry_revision` is deliberately not one of these: it is a
mutation-sequencing token advanced by each step's own response, seeded from
the client and then owned locally.

**Validation:** `vaults/vaultCollection.test.ts`, then the consumer suites
(`App.*.test.tsx`, `components/graph/GraphPage.test.tsx`,
`components/StatsPage.test.tsx`, `components/NotePage.test.tsx`,
`features/settings/VaultSettingsIndex.test.tsx`), then full frontend checks.

### Frontend API, authentication, and shared wire contracts

**Kind:** infrastructure/shared contract.

**Owned paths:**

- `frontend/src/api/api.ts`
- `frontend/src/api/apiError.ts`
- `frontend/src/api/proxySignIn.ts`
- `frontend/src/lib/unattended.ts`
- `frontend/src/components/SignInPrompt.tsx`

**Shared path:** `frontend/src/types.ts`.

**Contract and responsibility:** same-origin, time-bounded fetch (the browser
adds the sign-in cookie itself, and no code here can read it), unauthorized
notification, error extraction,
the sign-in marker and sign-in prompt for a proxy in front of Hatchdoor (#812),
and cross-capability TypeScript representations of backend payloads. A feature
may own its wire types when all consumers go through that feature's public
entry point, as Search now does.

`apiError.ts`'s `readJson` (#845) returns the parsed body or throws a
`ReadFailure` carrying a `message` ready to show, the server's `code`, `status`
and `retryable` (true when unsaid), and `serverAway`. The Vault list, the
explorer's tree and changed notes, the note page with its links and saved
queries, the graph, Statistics and Settings read through it; Search still pairs
`apiFetch` with `readErrorMessage`. `serverAway` means that Hatchdoor did not
answer: nothing did, a 502, 503 or 504 came without the `code` of Hatchdoor's
own error body, which is a proxy speaking for it, or a successful answer was
not JSON. The message is then `SERVER_AWAY`. The server's `code` and `message` are never
changed for agents: the wording is the web app's. `note_unreadable` covers two
cases, and only the ending of the server's message tells a note that is not
valid UTF-8 from one that is not a regular file; `apiError.test.ts` holds
`src/vault_read.rs` to both sentences.

`apiFetch` does not follow redirects, since Hatchdoor's API sends none, and
tells the unauthorized handler who refused a request (`AuthRefusal`): a `401`
marked `X-Hatchdoor-Auth: required` is `"hatchdoor"`; an unmarked `401` or an
`opaqueredirect` is `"proxy"`. `notifyUnauthorized()` reports `"hatchdoor"`.
A `403` marked `X-Hatchdoor-Https` (`src/door.rs`), `required` or
`required-everywhere`, goes to the handler of `onHttpsNeeded`, and `App.tsx` then shows `HttpsNeededPage` in place of everything (#1045).
`proxySignIn.ts` owns `SIGN_IN_MARKER`, the query parameter that sends one
navigation past the worker to the proxy: `signInAddress` builds the marked
address, `startProxySignIn` notes the trip in session storage and replaces
the page with it, and `takeSignInMarker` strips the marker at boot and
remembers the trip for the page's life. The marker's value is the trip's id,
which starts with the time it began; at boot it goes to the worker in a
`SIGN_IN_END` message, so the worker stops letting navigations through for
that tab's trip and keeps on for another's (#814). The worker's half,
`frontend/public/sign-in-trip.js`, is outside the module inventory and changes
with this module; `signInTripWorker.test.ts` is its focused test. `sign-in-trip.js` repeats
the marker's and the message's names, which `proxySignIn.test.ts` holds. The marker is the loop guard; the
note, which counts once and for a minute, covers a proxy that returns without
the query, and the marker alone still guards with site data blocked. An
admitted request does not end the trip, since a proxy may admit some paths
and refuse others. `SignInPrompt` offers "Try sign-in again" and "Sign in to
Hatchdoor", because a proxy that strips the marker header makes Hatchdoor's own
`401` look like the proxy's; its help link is `CONTEXTUAL_HELP.signInRequired`.

The sign-in prompt has no stylesheet of its own. It is built from Shared UI:
`UiButton`, and the `.modal-backdrop`, `.modal-panel` and `.modal-actions` rules
in `App.css`, so a change to any of those reaches it. Its own rules
(`.modal-backdrop.sign-in-prompt` and the `.sign-in-prompt-*` ones) sit beside
them in `App.css`. Its `z-index: 1000` is one below
`.help-panel.is-above-dialogs` in `help.css`, because Help opens over the
prompt; change the two together.

**Consumers:** almost every data-backed frontend capability.

**Coordination rule:** `types.ts` is not owned by whichever feature needs one
new field. Contract changes must list the backend serializer and all frontend
consumers. New feature-local types should remain local unless genuinely shared.

**Invariants:** no credential in an address, in storage or in page memory, but for the token
the web app of 2.x left in storage: Signing in alone reads it, sends it to
`/api/v1/setup/old-token` and removes it once the server is set up (#1050). The
unauthorized notification fires only for a refusal answering a request sent
since the last sign-in (`noteSignedIn`), so answers in flight from before it
cannot lock the new session (#339). `noteSignedInAgain` is that same call over an
app that stayed mounted, and tells the listeners of `onSignedInAgain`, today
`NotePage`, to send what was refused meanwhile (#1035).

**Validation:** API/error tests, affected feature/consumer tests, and typecheck.
`clientAuditContracts.test.ts` audits UI, PWA, and CSS source contracts; it does
not verify Rust-to-TypeScript wire compatibility.

### Signing in

**Status:** Added by #1034; #1036 built the person's own page.

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/signing-in/index.ts`
- `frontend/src/features/signing-in/signInApi.ts`
- `frontend/src/features/signing-in/AccessBox.tsx`
- `frontend/src/features/signing-in/AddAuthenticator.tsx`
- `frontend/src/features/signing-in/digits.ts`
- `frontend/src/features/signing-in/passwordRules.ts`
- `frontend/src/features/signing-in/SignInPage.tsx`
- `frontend/src/features/signing-in/SetupPage.tsx`
- `frontend/src/features/signing-in/UpdatedPage.tsx`
- `frontend/src/features/signing-in/InvitePage.tsx`
- `frontend/src/features/signing-in/ResetPage.tsx`
- `frontend/src/features/signing-in/SentLink.tsx`
- `frontend/src/features/signing-in/FirstWayIn.tsx`
- `frontend/src/features/signing-in/useFirstWayIn.ts`
- `frontend/src/features/signing-in/YourSignIn.tsx`
- `frontend/src/features/signing-in/OwnDevices.tsx`
- `frontend/src/features/signing-in/OwnWaysIn.tsx`
- `frontend/src/features/signing-in/OwnService.tsx`
- `frontend/src/features/signing-in/ChooseWayIn.tsx`
- `frontend/src/features/signing-in/ServiceReturnPage.tsx`
- `frontend/src/features/signing-in/serviceTrip.ts`
- `frontend/src/features/signing-in/Proof.tsx`
- `frontend/src/features/signing-in/useProof.ts`
- `frontend/src/features/signing-in/useStillHere.ts`
- `frontend/src/features/signing-in/useSlowed.ts`
- `frontend/src/features/signing-in/HttpsNeededPage.tsx`
- `frontend/src/features/signing-in/SinceLastVisit.tsx`
- `frontend/src/features/signing-in/DemoRefusal.tsx`
- `frontend/src/features/signing-in/WhenPublic.tsx`
- `frontend/src/features/signing-in/publicTime.ts`
- `frontend/src/features/signing-in/ListOf.tsx`
- `frontend/src/features/signing-in/joinNames.ts`
- `frontend/src/features/signing-in/ErrorLine.tsx`
- `frontend/src/features/signing-in/looks.ts`
- `frontend/src/features/signing-in/deviceWords.ts`
- `frontend/src/features/signing-in/ownPage.ts`
- `frontend/src/features/signing-in/ownParts.ts`
- `frontend/src/features/signing-in/FormButtons.tsx`
- `frontend/src/features/signing-in/signing-in.css`
- `frontend/src/lib/appCovered.ts`
- `frontend/src/lib/appPerson.ts`

**Public contract:** `SignedOutPage`, what a browser that is not signed in sees
(the sign-in page, "This Hatchdoor isn't set up yet", "Hatchdoor was updated" (#1050) or "Nobody can sign in
right now", as `GET /api/v1/session` answers); `SetupRoute`, the page `/setup`
that a setup link opens; `InviteRoute`, the page `/invite` that an invite link
opens (#1037), and `ResetRoute`, the page `/reset` that a reset link opens (#1038),
which both ask first when somebody else is signed in (`SentLink`); `ServiceReturnRoute`, the page `/auth/callback` that the outside sign-in
service sends a browser back to (#1047); `SignInRoute`, the page `/sign-in`, where the password box is
while the app goes straight to the service (#1048); `SERVICE_PATHS`, the two addresses to give that service, `SIGN_IN_PATH`, that of the password box, and `noteProofNews`, which clears what a trip for a proof came to; `YourSignIn`, the "Your sign-in and agent keys" page in Settings, whose
parts are at `?page=you&open=<part>` (`ownParts.ts`), the agent keys of Agent keys UI
among them; `SinceLastVisit`, the dialog at the next
visit, which shows What's new, its child, only once there is nothing to ask.
`ownPage.ts` is the one client of `/api/v1/me` and holds the one copy both of
them show. `useProof` with `ProofField`, `ProvedDialog` and `ProofDialog` ask for
the proof, for every later change that needs one: the code, the password of a person
without one (#1046), or for somebody with neither a trip to the service (#1048), whose outcome
`lastProofNews` keeps for the page they come back to. `useFirstWayIn` with
`FirstWayIn` is the choice of a password and an authenticator app, for the setup,
an invite and a reset link. `ChooseWayIn` is the step before it, on the first two, while a service is
connected (#1048). `useSlowed` is the wait after too many wrong tries, for every
form that sends a secret: `useProof` carries it as `slowed`, and a form with a button of its own
gives that button `sendLabel` (#1045). On a demo `useProof` and `ProvedDialog` show `RefusedOnADemo`
in place of a form's buttons, and `DemoRefusal` is the message alone (#1053). `WhenPublic`, `whenPublic`, `notesOpen` and
`PublicTime` put in words when the server was a public demo, for the notice, Security and the
Public demo page. For `features/people/`, `features/security/`, `features/vault-access/` and `features/agent-keys/`: `ProvedDialog`, `FormButtons`, `lastUsed`, `onDay`, `ErrorLine`, `ListOf`,
`joinNames`, `tieName`, `sendLabel`, `ManualLink`, `PasswordField`, `OwnTie`, `useStillHere`, `takeBack` (what the notice kept by `say` undoes, #1040), `useOwnPage`, `useOwnPageAsRead`, `loadOwnPage`, `say`, `send`, `readSession`, `Refusal` and
`NOT_REACHED`. `useAmAdmin` tells the app whether the reader is an admin, `null`
until the server said so; `App.tsx` reads the session again when the Vault list
disagrees (#1039). `signInApi.ts` is the one client of the sign-in routes and owns
their wire types, and keeps the last sign-in name in local storage
(`lastSignedInAs`) until somebody signs out, with the person's id beside it.
`lib/appPerson.ts` holds that id and whose app this page is: `appPerson()` is
one person from the moment the page knows whom until it loads again, and
`isSomeoneElseSignedIn()` says that the browser is somebody else's by now, in
this tab or another (#1062). `AddAuthenticator` is the one
drawing of adding an authenticator app, for setup and for a sign-in (#1035).

**Consumers:** `App.tsx` (`SignedOutPage`, `HttpsNeededPage`, `SetupRoute`, `InviteRoute`, `ResetRoute`, `ServiceReturnRoute`, `SignInRoute` and `SinceLastVisit`, with `KeptEdit`, `lastSignedInAs` and
`readSession`, `lastProofNews` and `noteProofNews`), `features/security/` (`SERVICE_PATHS` and `SIGN_IN_PATH`),
`features/settings/SettingsPage.tsx` (`YourSignIn`), `features/settings/settingsApi.ts` (`send`), `features/people/`,
Agent keys UI, the First-run checklist, and for `lib/appPerson.ts`
`App.tsx`, `lib/writeDrafts.ts`, `api/api.ts` and `NotePage.tsx`.

**Consumed dependencies:** `lib/nothingChanges.ts`, `api/api.ts`, `lib/reloadGuard.ts` (`HeldEdit`),
`lib/clipboard.ts`, `lib/storage.ts`, `app/constants.ts`,
`hooks/useIsMobile.ts`, Shared UI and `components/Brand.tsx`, the Help
reader's links, Agent keys UI (the pages of a person's own keys), and Settings' `SettingsModal`, `SettingsPart`, `KeptNotice`, `OpenLine`, `SettingsLine`, `formatWhen`, `useHasUnsavedSettings`, `UnsavedAreLost`
and form classes.

**Invariants:** a trip to the outside service keeps in the tab's storage which page to go on to,
never an address elsewhere, and no secret but the code of the setup or invite link it goes back to; `serviceTrip.ts` hands over once what the service sent,
and the server decides what it came to. The code of a setup, invite or reset link stays behind the `#` of the
address, travels in a request's body, and leaves the address bar once the person
is in. A
password is held in the form's own state and nowhere else. The screens follow
sections 38 to 40 of the design system. When a sign-in ends while a note holds an
unsaved edit, `App.tsx` keeps the app mounted under the page, `inert` and
hidden, and passes the page a `KeptEdit`: whose edit it is, the note's title, and
whether it saves by itself. That is decided once, at the first refusal, because
a hidden page loses its focus and its hold. Only the same person signing in
gets the app back, and `noteSignedInAgain` then has the note page save;
while the page is up, `lib/appCovered.ts` tells the app's shortcuts and the
unsaved-changes question to stand back, and what the app draws on the body is
hidden.
"Not <name>?" unmounts it before anybody else can sign in, and any other
sign-in starts the app over (#1035): by a remount for the same person or on a
page that knew nobody, and for somebody else by taking the app off the screen
and loading the page again (`reloadByItself`), since a save or a read still on
its way would go on as the first person's. `App.tsx` also does that when
another tab signs somebody else in, and when the session it asks for at every
page load names somebody else than the browser remembers (#1062).

**Coordination paths:** `App.tsx`, `App.css` (which imports the stylesheet),
`src/handlers/people.rs`, `src/handlers/own_page.rs`, and the manual headings that
`features/help/contextualLinks.ts` names.

**Validation:** `App.startup-auth.test.tsx`, `YourSignIn.test.tsx`, `DemoRefusal.test.tsx` (each kind of change a demo refuses, across features),
`SinceLastVisit.test.tsx` (both against `frontend/src/test/ownPageServer.ts`),
`App.proxy-sign-in.test.tsx`, for `lib/appPerson.ts` also `api.test.ts`,
`writeDrafts.test.ts` and `NotePage.gone.test.tsx`, and full frontend checks.

### Security page

**Status:** Added by #1046.

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/security/index.ts`
- `frontend/src/features/security/security.ts`
- `frontend/src/features/security/words.ts`
- `frontend/src/features/security/SecurityPage.tsx`
- `frontend/src/features/security/WhatWasTried.tsx`
- `frontend/src/features/security/SigningInRules.tsx`
- `frontend/src/features/security/HowPeopleReach.tsx`
- `frontend/src/features/security/SignInService.tsx`
- `frontend/src/features/security/Control.tsx`
- `frontend/src/features/security/SecurityDot.tsx`
- `frontend/src/features/security/PlainHttpNote.tsx`
- `frontend/src/features/security/security.css`

**Public contract:** `SecurityPage`, the page `?page=security` in Settings for admins, with
its parts at `&open=lately`, `codes`, `length`, `reach`, `proxy`, `service`, `connect-service` (#1047), `change-service` (#1049), `folder` (what adds a place for home folders, #1051), and `demo` and `pick-demo-person` (the Public demo page, #1052); `useSecurityNews`, whether
something happened that this admin has not seen, with `SecurityDot`, the mark, and `SECURITY`,
the address the marked button opens; `PlainHttpNote`, the note on a shared server without
HTTPS. `security.ts` is the one client of `/api/v1/security` and holds the one copy of its
answer. `words.ts` decides what needs a look and in which order.

**Consumers:** `features/settings/SettingsPage.tsx`, `features/people/PeopleAndGroups.tsx`,
`app/ExplorerPane.tsx` and `app/AppTopbar.tsx`.

**Consumed dependencies:** `lib/nothingChanges.ts`, `api/api.ts`, Settings' `saveProved`, `SettingsPart`, `SettingsLine`,
`KeptNotice` and form classes, Signing in's proof, own page and request helpers, People and
groups' `loadPeople` and the chip classes of `people.css`, Settings' `CopyLine` and `NoHomeFolders`, Signing in's `HomeFolders`, `hooks/useIsMobile`, and the Help reader's links.

**Invariants:** the page tells the server that it was seen only after it has shown what was
new, and keeps that marked until the reader leaves. The mark is looked up for an admin only.
A switch the server would refuse cannot be pressed; the server decides all the same. The
screens follow sections 39, 40 and 47 of the design system.

**Coordination paths:** `SettingsPage.tsx`, `App.css` (which imports the stylesheet),
`src/handlers/security.rs`.

**Validation:** `SecurityPage.test.tsx` (against `frontend/src/test/securityServer.ts`) and
full frontend checks.

### People and groups

**Status:** Added by #1037. #1038 added reset links and removing a code, #1039 the
Vaults a removed person leaves without an owner, #1040 the groups, and #1049 removing an account
at the outside sign-in service.

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/people/index.ts`
- `frontend/src/features/people/people.ts`
- `frontend/src/features/people/words.ts`
- `frontend/src/features/people/PeopleAndGroups.tsx`
- `frontend/src/features/people/PersonPage.tsx`
- `frontend/src/features/people/GroupPage.tsx`
- `frontend/src/features/people/VaultLines.tsx`
- `frontend/src/features/people/Chips.tsx`
- `frontend/src/features/people/useMembership.ts`
- `frontend/src/features/people/NameDialog.tsx`
- `frontend/src/features/people/OneTimeLinkDialog.tsx`
- `frontend/src/features/people/people.css`

**Public contract:** `PeopleAndGroups`, the page `?page=people` in Settings, with a
person's page at `&person=<id>` and a group's at `&group=<id>`, which lead back to the
table of who can open what with `&from=access`; `usePeople`, the people and the groups, for
the count in the index of Settings and for Vault access, with `ListedPerson` and
`ListedGroup`, and `loadPeople`; for Agent keys UI `Chips`, `changePeople` and `timeLeft`. `people.ts` is the one client of `/api/v1/people` and
`/api/v1/groups` and holds the one copy of the list, read again after every change.

**Consumers:** `features/settings/SettingsPage.tsx`, `features/vault-access/`, Security page
(`loadPeople`, and the chip classes `.choice-chips` and `.choice-chip.is-word`) and Agent keys UI.

**Consumed dependencies:** `lib/nothingChanges.ts`, `api/api.ts`, `lib/clipboard.ts`, `vaults/`, Security page's
`PlainHttpNote`, Agent keys UI's `KeysOf` and `Pill`, and Vault access
UI's words for the Vaults a removal leaves without an owner and its account of who loses
what (`effectsOf`, `useHeldEffects`, `EffectList`), its reading of access lists (`levelOf`,
`groupBehind`, `grantOf`, `withoutGrant`, `withoutMember`, `useKnownVaults`) and its words for
a level (`LEVELS`, `LEVEL_WORDS`, `LevelLabel`), Settings'
`SettingsModal`, `SettingsPart`, `KeptNotice`, `SettingsLine` and form classes, and
Signing in's proof, own page and request helpers.

**Invariants:** an invite or reset link is held in the page's state until its dialog is
closed, and nowhere else. The buttons only follow the role the list gives; the
server decides. The screens follow sections 32, 39 to 41 and 44 of the design system.

**Coordination paths:** `SettingsPage.tsx`, `App.css` (which imports the
stylesheet), `src/handlers/people_page.rs`, `src/handlers/groups.rs`.

**Validation:** `PeopleAndGroups.test.tsx` (against
`frontend/src/test/peopleServer.ts`), `Groups.test.tsx` (against
`frontend/src/test/sharingServer.ts`), `SettingsPage.test.tsx`, and full frontend
checks.

### Agent keys UI

**Status:** Added by #1042; the levels manage and admin by #1043.

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/agent-keys/index.ts`
- `frontend/src/features/agent-keys/agentKeys.ts`
- `frontend/src/features/agent-keys/agentApps.ts`
- `frontend/src/features/agent-keys/keyForm.ts`
- `frontend/src/features/agent-keys/usedWhen.ts`
- `frontend/src/features/agent-keys/useKeyVaults.ts`
- `frontend/src/features/agent-keys/KeyBlock.tsx`
- `frontend/src/features/agent-keys/KeyLines.tsx`
- `frontend/src/features/agent-keys/KeyFields.tsx`
- `frontend/src/features/agent-keys/KeyPages.tsx`
- `frontend/src/features/agent-keys/CancelKey.tsx`
- `frontend/src/features/agent-keys/EveryonesKeys.tsx`
- `frontend/src/features/agent-keys/AgentSwitch.tsx`
- `frontend/src/features/agent-keys/agent-keys.css`

**Public contract:** `OwnKeys`, `MakeKey` and `ChangeKey`, the keys on a person's own page
and the forms behind them; `KeysOf`, somebody's keys on their page for an admin, and
`EveryonesKeys`, all of them on Agent access (MCP); `AgentSwitch`, one of the two switches
over every key, with the question that asks for the proof; `KeyBlock`, a new key with what
to paste for each agent app; `KeyNotice`, `Pill`, `usedWhen`, `useNamesOf`, `isHeld` and
`endsIn` for the pages that name a key; `tokenFrom2x` and `SharedTokenNotice` for the token of 2.x,
which the forms offer only less than it has (#1051). `KeyLevel` is a grant's level and two more, with its
words in `KEY_LEVELS`. `keyForm.ts` holds what an admin key changes in the form: every Vault,
and an end date that has to be there. `agentKeys.ts` is the one client of the two
`agent-keys` routes, and `agentApps.ts` the one place with the text for each agent app.

**Consumers:** Signing in (the own page and the notice at the next visit), People and groups
(a person's page), `features/settings/SettingsPage.tsx`, and the First-run checklist.

**Consumed dependencies:** `lib/nothingChanges.ts`, `api/api.ts`, `lib/clipboard.ts`, `vaults/` for the names of
Vaults, Signing in's own page, proof and request helpers, People and groups' list and chips,
Settings' page frame, modal, line and form classes and its container `settings-main`, and
`hooks/useIsNarrow.ts`, which says when the keys are lines and not a table (#1095).

**Invariants:** a secret is held in the state of the page that made it and nowhere else, and
is gone when that page closes. What a key does is the server's to say; the page only
repeats it, and says which of the two switches holds it back. The screens follow section
46 of the design system.

**Coordination paths:** `YourSignIn.tsx`, `PersonPage.tsx`, `SettingsPage.tsx`, `App.css`
(which imports the stylesheet), `src/handlers/agent_keys.rs`, and the client examples in the
manual's *Connect your agent*. `agentApps.ts` writes the key into the text to paste, where the
manual has a placeholder and, for Codex, an environment variable.

**Validation:** `OwnKeys.test.tsx` (against `frontend/src/test/ownPageServer.ts`),
`EveryonesKeys.test.tsx` (against `frontend/src/test/peopleServer.ts`),
`SettingsPage.test.tsx`, and full frontend checks.

### Vault access UI

**Status:** Added by #1039. #1040 added groups and the table of who can open what, and
#1041 giving a Vault away and the removed Vaults.

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/vault-access/index.ts`
- `frontend/src/features/vault-access/vaultAccess.ts`
- `frontend/src/features/vault-access/AccessList.tsx`
- `frontend/src/features/vault-access/ShareVault.tsx`
- `frontend/src/features/vault-access/OwnAccess.tsx`
- `frontend/src/features/vault-access/GiveVault.tsx`
- `frontend/src/features/vault-access/RemovedVaults.tsx`
- `frontend/src/features/vault-access/removedVaults.ts`
- `frontend/src/features/vault-access/AccessTable.tsx`
- `frontend/src/features/vault-access/SquareMenu.tsx`
- `frontend/src/features/vault-access/EffectList.tsx`
- `frontend/src/features/vault-access/effects.ts`
- `frontend/src/features/vault-access/useKnownVaults.ts`
- `frontend/src/features/vault-access/pressed.ts`
- `frontend/src/features/vault-access/reach.ts`
- `frontend/src/features/vault-access/access-table.css`
- `frontend/src/features/vault-access/vault-access.css`

**Public contract:** for a Vault's page in Settings: `ShareVault` (the window),
`SharedWith` (the line under the title), `AccessList`, `CannotRead` (what an admin
reads on a Vault they have no access to, with the step that gives it), `YourAccess`,
`CannotLeave`, `LeaveVault` and, for an admin, `GiveVault`; `AccessTable`, the page
`?page=access`; and `RemovedVaults`, the page `?page=removed` (#1041), with
`useRemovedVaults` for its count in the index. `removedVaults.ts` is the one client of
`/api/v1/removed-vaults` and of a Vault's `owner` route. `reach.ts`
works out levels and routes from a Vault's `access`, and what a change to it would take
from whom (`movesBetween`); `effects.ts` does so for several Vaults. `useKnownVaults` says
whether the list could be read at all: nothing is said of who loses what without it. `isOwn`, `manages`, `canRead`, `canChange`, `canDo` and `whose` read a
Vault's `access`.
`vaultAccess.ts` is the one client of `/api/v1/vaults/{vault_id}/access/{person_id}` and
`access/groups/{group_id}`, and reads the Vault collection again after every change.

**Consumers:** `features/settings/VaultSettingsIndex.tsx` and `SettingsPage.tsx`, and
`features/people/`.

**Consumed dependencies:** `lib/nothingChanges.ts`, `vaults/`, the corner card (`setWriteNotice`, handed down by
`App.tsx`), `features/people`'s `usePeople`, `loadPeople` and `shownName`, Signing in's
request helper, `useOwnPage`, `ProvedDialog` and `DemoRefusal`, and Settings' `NoHomeFolders`, page frame,
modal, line and form classes.

**Invariants:** a Vault without `access` (a demo's) counts as the reader's own. What is
shown follows `level` and `manages` as the server gave them; the server decides. The
screens follow sections 42, 43 and 45 of the design system. The list of who loses what is
worked out in the browser from what the server listed, for the reader to decide on; the
server decides who has access. When access ends with a note open,
`NotePage` keeps what is not saved and moves it to Unsaved drafts on leaving
(`savingEndedBy` in `api/writeApi.ts` names the refusals); a note with nothing unsaved
leaves the screen once its Vault is out of reach.

**Coordination paths:** `VaultSettingsIndex.tsx`, `SettingsPage.tsx`, `App.css` (which
imports the stylesheet), `App.tsx`, `frontend/src/types.ts`, `src/handlers/vaults.rs`,
`src/handlers/removed_vaults.rs`.

**Validation:** `VaultAccess.test.tsx`, `AccessTable.test.tsx` and `OwnVaults.test.tsx` (against
`frontend/src/test/sharingServer.ts`), `reach.test.ts`,
`VaultSettingsIndex.test.tsx`, `SettingsPage.test.tsx`, and full frontend checks.

### Startup and model setup UI

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/startup/StartupGate.tsx`
- `frontend/src/startup/useStartupStatus.ts`
- `frontend/src/styles/startup.css`

**Public contract:** `StartupGate` (a pure, prop-driven presentational
component — it no longer polls itself) and `useStartupStatus`, the shared
hook that polls `/api/startup-status` and owns the model-setup actions
(accept/decline Gemma, retry). An action the server refuses, or a request
that never arrives, leaves the status as it was and sets `actionError` to
the server's `error` sentence or a connection sentence, without throwing
(#642); `StartupGate` shows it as a `role="alert"` under the terms choice,
and `SearchDialog` under its **Retry setup** block (`modelSetupError`,
threaded through `App.tsx`'s `VaultWorkspace`). The gate reads the status's
`step` to say "Loading" once the download has finished, and "Connecting",
with the status's `message`, for the `connect` step, which never names the
server (ADR-56). The poll runs once a second while it succeeds;
after a failed or unreachable poll it backs off (`startupPollDelay`: 2s, 4s,
8s, capped at 30s) and returns to 1s on the first success (#333). Production `App.tsx` resolves Vault discovery
before enabling this polling, so broken-registry and zero-Vault workspaces
never poll or gate; it passes the resulting discovery plus startup
`status`/`retryModelSetup` to its internal `VaultWorkspace` composition and
the gate inputs to `StartupGate` (#150: the gate
shrinks to exactly the `terms_required`/first-`downloading` model step —
`hasSteppedPastGate` latches true the first time any other state is
observed and never re-arms, so a later retry-triggered `downloading` never
reopens the full-screen gate). `terms_required` is the exception to the
latch (#339): nothing else in the app can accept or decline Gemma, so it
gates again after the latch. A demo instance never gates on `terms_required`,
latched or not, since its server 404s the choice (`StartupGate` takes the
collection's `demoMode`); the search dialog's demo sentence covers it. The gate
also holds its decision until discovery has resolved and the first startup
answer has landed (#339), rendering a bare `.startup-shell` meanwhile, so the
workspace is never mounted only to be unmounted a fetch later when that
answer gates; a failed poll (`connectionIssue`) releases the hold, and a
zero-Vault or broken-registry workspace, which never polls, is never held.
Every other state — `scanning`, `indexing`, `ready`, `failed`, a post-latch
`downloading`, and anything registry- or zero-Vault-related the gate never
observed in the first place — renders the ordinary workspace, which reads
the same `status` for its own surfaces: `app/ExplorerPane.tsx`'s Scope zone
slot (`StartupProgress`, which `App.tsx`'s `deriveStartupProgress` also
derives for a post-latch `downloading`, #339) and
`features/search/SearchDialog.tsx`'s work-in-flight/downloading/terms/failed
blocks. The latch itself is read and written through `lib/storage.ts`'s
guarded helpers, so blocked site data leaves it unset rather than throwing.

**Consumed dependencies:** shared API client, theme hook, and the Help
reader's `ContextualHelpLink` and `CONTEXTUAL_HELP` (the model choice's
"How does this work?" link, #423).

**Coordination paths:** `App.tsx`, `app/ExplorerPane.tsx`,
`features/search/SearchDialog.tsx`, backend startup/model setup handlers and
types, and shell-wide styles.

**Validation:** `StartupGate.test.tsx`, `useStartupStatus.test.ts`,
`App.startup-auth.test.tsx`, `SearchDialog.test.tsx`, and full frontend
checks.

### Vault explorer

**Kind:** product capability.

**Owned paths:**

- `frontend/src/components/Explorer.tsx`
- `frontend/src/components/ChangesPanel.tsx`
- `frontend/src/hooks/useVaultTree.ts`
- `frontend/src/hooks/useTreeKeys.ts`
- `frontend/src/hooks/useRevealOpenNote.ts`
- `frontend/src/hooks/useTreeMemory.ts`
- `frontend/src/lib/treeRows.ts`
- `frontend/src/lib/folderPaths.ts`
- `frontend/src/lib/noteCandidates.ts`
- `frontend/src/lib/notePath.ts`
- `frontend/src/lib/vaultTrees.ts`
- `frontend/src/styles/layout-explorer.css`

**Public contract:** `useVaultTree`, explorer tree/list components, derived
folder paths, flattened note candidates, and the two hooks
`app/ExplorerPane.tsx` calls for the tree it composes, `useTreeMemory` and
`useRevealOpenNote` (#847). Since #192 the tree route sends
notes without a `vault_id` — the tree they hang from carries it — so
`lib/vaultTrees.ts` stamps each note with its Vault as the response is parsed,
before `useVaultTree` merges or flattens the trees and the grouping is gone.
Each flattened candidate (`NoteCandidate`) also carries its Vault-relative
`relativePath`, built from the folder chain and the note's title, which is its
file name; the editor writes a Markdown link's path from it (ADR-33).
`WireVaultTree` is the payload shape and `VaultTree` the attributed one every
component below the hook consumes. A folder's optional `files` (#579,
ADR-53) are its Obsidian canvases, stamped with the Vault like its notes;
`FolderTree` lists each after the folder's notes as a `.file-link` row with
`CanvasIcon` in the index's column. The row is a plain download link to the
asset route, never a route of the app. The sidebar is three zones — the
shell-owned Scope zone, a scrolling nav, and a fixed footer holding the rail
of whole-vault destinations beside the create action (#530) — and
`.explorer-nav` is the scroll container the shell restores scroll position
against, not the pane itself. On desktop with more than one enabled Vault,
the Scope zone (#138, `app/ExplorerPane.tsx`) is pinned above the nav; it shares this
file's CSS but is not part of this capability's owned React contract.
`ChangesPanel` is a folding section at the top of the nav, in Recently viewed's shape, taking `collapsed`/`onToggleCollapsed` from the shell (#530; it was a panel a rail toggle opened). It lists notes changed on disk, newest first across every Vault in scope with no per-Vault share (#341). `useVaultTree` asks `/recent` for the 15 rows the panel shows, or for as many as Home wants when its second argument, `rowsWanted`, asks for more, and never fewer than the last answer held within a scope, so a refresh keeps the length (#850). Its third, `visit`, makes a later visit to Home ask again for a length that failed. Each read starts from the top, so one answer is one consistent list. `modifiedNotesTotal`, the answer's own `total`, is what the panel's head count and its `and N more` link to Home's list count from. When only the longer read fails, the rows stay and `moreModifiedNotesError` says why; `loadMoreModifiedNotes` tries again. It deliberately carries no unread
count, because distinguishing external changes from the user's own edits needs
backend data that does not exist yet. Changed on disk carries the shared
`VaultPrefix` provenance marker (#140) on each row when scope is `all` and
more than one Vault is enabled. Recently viewed is a viewing history rather
than a collection read, so it spans Vaults at every scope: it carries the
prefix whenever more than one Vault is enabled, and keys its rows by Vault
plus slug (#334). A single-Vault instance renders neither prefix. `useVaultTree` also exposes `modifiedNotesPartial` and
`modifiedNotesMissingVaults` from the `/recent` read's own envelope (#141);
`ChangesPanel` never banners a partial read — a trailing warn-ink line below
the last row names only the missing Vaults, and `StateBlock tone="error"`
replaces the empty state outright when nothing is usable. A read whose only
non-fresh Vaults are `stale` names none, so it renders as a complete one
(#585). A `/recent` read
that failed outright is `modifiedNotesError`, which `ChangesPanel` renders as
a `Could Not Load` error block with Retry rather than as "Nothing has changed
on disk yet" (#334), and Home shows in place of its own empty sentence. With
the server away it reads "Could not check for changed notes.", and `treeError`
says that the server could not be reached. A failed read for a scope that has
nothing loaded drops the previous scope's tree, so the failure shows (#845). Every tree and recent read carries the current scope's
`AbortSignal`; a scope change aborts it, and a read answers only while it is
the newest of its kind for the scope it was started under, so a slow `all`
answer can never land after the narrowed one that replaced it (#334).
`useVaultTree` reads once per collection revision: it records the
`collection_revision` its loaded tree came back with, and a revision event
matching it is not a reload. A read still open is awaited before that
comparison, because the discovery revision lands while the very first tree
read is in flight and there would otherwise be nothing to compare against. A
collapsed folder renders none of its children, so a whole Vault costs a
handful of rows rather than one per note; the cost is that find-in-page does
not reach a note inside a collapsed folder.

`FolderTree` is a `role="tree"` (#847). A folder is a `.folder-row` and a note
or file a `.note-link`, each a `role="treeitem"` with its `aria-level`, and a
folder's rows sit in a `role="group"` right after it. `useTreeKeys` works from
that markup: it moves focus with the arrows, Home and End, toggles a folder
with Enter or Space, and leaves a note or file to the browser's own link. Every row renders with
`tabIndex={-1}` and the hook puts the tree's one Tab stop straight on the
element (and on that folder row's `+` button), so a key press renders nothing; a row's `data-row-key` is how it finds
the last row used. The Vault heads of the accordion are buttons outside the
tree. `NoteNode` and `FileNode` are memoised, which is what keeps a folder's
toggle quick with thousands of rows open.

`lib/treeRows.ts` finds the open note's row (its `aria-current="page"`) and
scrolls it into view by setting `.explorer-nav`'s own position, never with
`scrollIntoView`, which would move the page to reach a closed phone drawer.
`useRevealOpenNote` does that once per opened note, after the sidebar's lists
have loaded, once more when Recently viewed takes that note in if the reader
has not scrolled, and each time the drawer opens. A save also hands over a new
Recently viewed list and must not scroll. It never moves focus. `App.tsx`
restores the stored scroll position in a layout effect so that this comes
after it.

`FolderTree`'s and `ExplorerPane`'s `onExpandedFoldersChange` carry an
`ExpandedFoldersUpdate`, a function of the previous record rather than a whole
next record, and the accordion applies its per-Vault namespacing inside it
through `app/vaultAccordion.ts`'s `vaultFolderUpdate`, so writes from several
folders in one batch each see the others (#305).
Showing the open note's folders is temporary and never written to the record (#365); only the reader's own toggle is. `useTreeMemory` remembers the folders the reader closed above the open note for that note alone, and they win over the record, so a note's folders close again when the reader moves on and reopen for a later note inside them. `app/ExplorerPane.tsx` holds it, with the last row used in each tree, because `FolderTree` unmounts when its Vault folds or the scope changes (#847). The tree read's own `partial` (`treePartial`)
and the Vaults it left out (`treeMissingVaults`) reach `app/ExplorerPane.tsx`
(#334): a trailing `.explorer-tree-partial` warn-ink line under the tree
names them, an unfolded accordion Vault the read left out says it did not
answer instead of showing an empty section, and a settled read with no tree
at all shows a `Nothing Found` error block with Retry rather than a blank
pane. At exactly one enabled Vault the flat tree's `Notes` head carries that
Vault's `VaultSlot`, since no Scope zone, accordion or mobile scope row
renders there. While that slot reports a condition the head takes
`.is-pinned` and sticks to the top or bottom edge of `.explorer-nav`, so a
long tree or long Changed on disk and Recently viewed lists never scroll it
out of view; on mobile, where the head sits in the closed drawer,
`app/AppTopbar.tsx` shows the same condition in a non-pickable
`.topbar-mobile-meta` row (#334). A healthy single Vault gets neither.
`useVaultTree` additionally exposes `vaultTrees` (#142): every participating
Vault's own tree, grouped rather than merged, straight off the `/tree`
read's own per-Vault array. The existing merged `tree` (via `mergeVaultTrees`)
is unchanged and still what narrowed-scope and single-Vault-instance
rendering use; `vaultTrees` exists only to feed the shell's per-Vault
accordion under `all` (`app/vaultAccordion.ts`, `app/ExplorerPane.tsx`).
`lib/notePath.ts`'s `pathToNoteIdentity` (moved out of `Explorer.tsx` to
resolve a lint rule against non-component exports from a component file) is
consumed the same way by both: `Explorer.tsx`'s own active-path folder
highlighting, and the shell's landing-Vault resolution, which needs it
synchronously off the URL rather than waiting on `activeNote`'s own content
fetch. Its `isNoteRoutePath` states the same route grammar
without decoding it, for the note-page renderer deciding whether an href in a
note body is a route the router should take.

**Consumed dependencies:** shared API/error utilities, shared wire types,
shared UI components (`components/ui.tsx`'s `VaultPrefix` and `StateBlock`),
`lib/vaultParticipants.ts`, and router links.

**Coordination paths:** `App.tsx`, `app/ExplorerPane.tsx`, `types.ts`,
`lib/stateCompare.ts`, `lib/vaultParticipants.ts`, responsive CSS, and backend
tree/recent/event endpoints.

**Validation:** folder/note-candidate/state comparison tests and affected App
navigation tests; `components/Explorer.test.tsx` covers nested folder
open/close and the active note's ancestors
(#305), plus the note's folders shown without being saved and the reader's close above the open note lasting until the note changes (#365); `app/ExplorerPane.test.tsx` covers the tree and list
components in composition, including the single-active-highlight invariant and the accordion's namespaced record staying empty for a shown note while a reader's close is saved under the Vault's key (#365).
`components/Explorer.keyboard.test.tsx` covers the keys, the Tab stop and the tree's roles, `lib/treeRows.test.ts` the scrolling, and `app/ExplorerPane.openNote.test.tsx` the accordion and the scroll following the open note (#847). Layout and the accessibility tree itself need a browser.
`hooks/useVaultTree.test.ts` covers the `/recent` read's partiality at three
and eight Vaults, the tree read's partiality, a failed `/recent` read, a
superseded `all` read answering after the narrowed one (#334), and the `/recent` read's length: fifteen rows, grown, kept on refresh, reset by scope, and a failed longer read (#341, #850); `app/ExplorerPane.test.tsx` covers the panel's fifteen rows, `and N more` link and head count (#341, #850).

### Search dialog

**Kind:** product capability; established feature boundary.

**Owned paths:**

- `frontend/src/features/search/index.ts`
- `frontend/src/features/search/types.ts`
- `frontend/src/features/search/SearchDialog.tsx`
- `frontend/src/features/search/useSearch.ts`
- `frontend/src/features/search/search.css`

Feature tests:

- `frontend/src/features/search/SearchDialog.test.tsx`
- `frontend/src/features/search/useSearch.test.ts`

**Public contract:** `frontend/src/features/search/index.ts` is the only public
TS/TSX entry point. It exposes `useSearch`, `SearchDialog`, Search wire and
selection types, and the `/api/search` payload consumed by the hook. Search CSS
is integrated separately through the `App.css` stylesheet aggregation seam.
`useSearch` takes no scope: the fetch is always `vaults/all/search`, at the
50-row ceiling `clamp_search_limit` allows, whatever the browsing scope is.
`SearchDialog` takes `vaults`/`scope` and shows the shared `VaultPrefix`
provenance marker (#140) on a result's path line whenever the visible rows
can span Vaults — the dialog's own filter on `all`, at more than one Vault —
the same multi-Vault condition Vault Explorer's lists use, read off the
filter rather than the browsing scope now that the two can differ. The path
itself elides head-first (`.result-path-text`) so the never-eliding prefix
always reads.
`useSearch` also exposes `searchPartial`/`searchMissingVaultNames` from the
search envelope (#141), rendered with the same never-a-banner rule
`ChangesPanel` uses: a trailing warn-ink line naming only the missing Vaults
below the last result, or `StateBlock tone="error"` replacing "No matching
notes" outright when nothing is usable. Ranking is unchanged either way. A
read with nothing to say, its only non-fresh Vaults `stale`, shows neither
(#585).

`SearchDialog` also carries its own Vault filter (#144) — a lens over the
answer in front of you, never the browsing scope, per #119's rule the
component structurally cannot violate (it has no `onScopeChange` prop at
all). `useSearch` exposes the raw `searchParticipants` (feeding per-Vault
facet counts) and `searchInitialVaultFilter` (pre-fills the filter from a
tag tap via `openSearchForTag(tag, vaultId)`, cleared the moment the dialog
closes). It exposes the answer's `close_match` as `searchCloseMatch`, and the
dialog says "No close match. These are the nearest notes." above the results
only when every Vault its filter shows has an entry and all are `false` (#846). The filter itself is local `useState` inside `SearchDialog`, not
lifted to `useSearch` — it dies for free because `App.tsx` only mounts
`<SearchDialog>` while `searchOpen` is true, so the component remounts
fresh on every open. It opens on `scope` and a tag tap overrides that, so
narrowing the sidebar decides what the reader is shown first without
deciding what was asked. Both seeds are filtered through the enabled Vaults
and fall back to `all`, because `useVaultScope` reconciles the stored browsing
scope only once discovery has answered and a tag tap can name any Vault: a
Vault disabled since it was last browsed would otherwise open the dialog
filtered to a row that does not exist. The seed runs once, so the chosen filter is also read through
the live collection on every render: a Vault that leaves the collection while
the dialog is open drops the filter back to `all` rather than leaving the
control reading "All results" while it hides every row (#334). The panel's
Tab trap counts only controls that are actually rendered, because the phone
field strip stays in the DOM under `display: none` on desktop. A Vault that was asked and did not answer keeps its seeded
selection but suppresses the "No results in X" line — the row's own `no
answer` and #141's partial sentence say what happened, and claiming the
Vault has no matches would be the exact lie #141 exists to prevent. Two shapes, one meaning: a `.search-facet-rail`
column beside the results on desktop (absent only at one enabled Vault),
and a `.search-field-strip` `Scope` field (§18's field grammar) below 920px
— both rendered unconditionally and toggled by the same CSS breakpoint
`responsive.css` already uses, so no `isMobile` prop crosses the boundary.
Mode is one `.search-mode` segmented Semantic / Keyword control at every
width (#530), the same grammar Settings' Git behaviour uses. Filtering is a
client-side `Array.filter` over the already-fetched results; no re-fetch, no
re-ranking. `buildFacetRows` has three row states, not two: a count, the
inert `no answer` condition for a Vault that was asked and did not answer,
and an empty slot for every Vault before any search has run, which keeps the
rail a selector from the moment the dialog opens rather than a column of
`0`s that means nothing yet.

`SearchDialog` also takes `startupStatus`/`onRetryModelSetup` (#150), the
shrunk startup gate's own data (`startup/useStartupStatus.ts`): while
`scanning`/`indexing` (and a post-latch `downloading`), a `.search-progress`
line under the controls says search is still indexing with the percentage
the Scope zone shows and which mode already answers (#530); it is never a
block above the results, Keyword results render under it, and only Keyword
may say "No matching notes" while it shows, since the semantic index has
not answered yet. The query input stays enabled and the topbar's search
entry point is never greyed. On a failed
model download it shows the reason with a "Retry setup" action instead of
the ordinary empty/error states. A post-latch `downloading` (the re-download
"Retry setup" starts) and `terms_required` get their own blocks too (#339),
so neither falls through to "No matching notes." With `demoMode` (#339) the
failed and terms states read "Search is unavailable right
now." with no action: never the server's operator diagnostic, never a retry
the server 404s in demo mode. All of these replace the normal
loading/error/empty rendering only — the facet rail and results list underneath are unaffected
(harmlessly empty, same as any other no-data state).

**Consumed dependencies:** shared API/error utilities, shared UI components
(`components/ui.tsx`'s `VaultPrefix` and `StateBlock`), the shared
`.field`/`.field-label`/`.field-input` grammar (`App.css`),
`lib/vaultParticipants.ts`, `lib/noteComments.ts`'s `hideComments` (result
snippets drop comments, #573), `lib/markdownSyntax.ts`'s `stripHighlights`
(snippets show a highlight's words without its signs, #572), the backend's
shared fence rule (`fence_marker` / `closes_fence` in `src/chunk/normalize.rs`,
mirrored by `SearchDialog.tsx`'s `dropFencedBlocks`: a snippet drops every
fenced block, backticks or tildes of any length, closed only by a run of the
same character at least as long, unterminated to the end, plus a block
opened behind list or quote markers, which the backend leaves as written,
#668), router navigation supplied by the shell,
`startup/useStartupStatus.ts`'s status shape, and backend Search.

**Coordination paths:** `App.tsx`, `App.css`, `NotePage.tsx` (tag taps hand
`openSearchForTag` this note's own Vault id), `startup/useStartupStatus.ts`,
backend search HTTP contract, and responsive CSS.

**Pilot constraint:** co-location or façade work is structure-only. It must not
change backend retrieval, ranking, cache, or MCP behavior.

**Boundary enforcement:** production TS/TSX files outside the feature must
import the directory entry point rather than its internal files; ESLint
enforces this with `no-restricted-imports`. The raw source-audit test is
explicitly exempt, and CSS aggregation remains the declared `App.css` seam.

**Validation:** the feature's `SearchDialog.test.tsx` and `useSearch.test.ts`,
`App.navigation-search.test.tsx`, and full frontend checks.

### Help reader

**Status:** Added by #417 (ADR-38 decision 3).

**Kind:** product capability.

**Owned paths:**

- `frontend/src/features/help/index.ts`
- `frontend/src/features/help/HelpProvider.tsx`
- `frontend/src/features/help/HelpPanel.tsx`
- `frontend/src/features/help/useHelp.ts`
- `frontend/src/features/help/helpPages.ts`
- `frontend/src/features/help/contextualLinks.ts`
- `frontend/src/features/help/ContextualHelpLink.tsx`
- `frontend/src/features/help/help.css`

Feature tests:

- `frontend/src/features/help/HelpPanel.test.tsx`
- `frontend/src/features/help/helpPages.test.ts`
- `frontend/src/features/help/contextualLinks.test.ts`
- `frontend/src/features/help/ContextualHelpLink.test.tsx`

**Public contract:** `frontend/src/features/help/index.ts` is the only public
TS/TSX entry point. `HelpProvider` (props `demoMode`, `signedOut` while the
sign-in page is up, which lifts the panel above it, and
`onOpenSetupChecklist`, #419, which adds a "Setup checklist" card to Home
that closes Help and calls it) owns whether Help is open,
the page it shows and the pages behind Back, and mounts the panel. `useHelp()`
returns `{ openHelp(page?, heading?), closeHelp, isOpen }`; outside a provider
it does nothing. `page` is a manual page name such as
`guides/how-to-set-up-a-git-backed-vault` (no page opens Home, `index`), and
`heading` is a heading anchor in the note slug rule; the panel scrolls to it.
`HELP_PAGES` names the pages other features open Help at. Since #423,
`CONTEXTUAL_HELP` is the one table of where each "How does this work?" link
opens Help (`{page, heading?, topic}` per screen or condition, typed
`ContextualHelp`; since #460 `topic` is a few plain words naming what the link
explains, required and different for every entry), with
`vaultConditionHelp(vault, paused)` and `gitConsoleHelp(vault)` choosing the
entry for a Vault's condition line and Git console, and `ContextualHelpLink`
(prop `to`, a `ContextualHelp`) is the link itself, a `.help-link` button that
reads "How does this work?" and whose accessible name is those words followed
by the topic. `helpLinkName(to)` returns that name, for tests that look a link
up by it. `contextualLinks.test.ts` reads `docs/user-vault` from disk and fails
when a page or heading in the table is missing, or when a topic is blank or
used twice. Help CSS is integrated through the `App.css` stylesheet
aggregation seam.

**Behaviour:** Help is an overlay beside the work (the #417 resolution): fixed
to the right under the topbar, the screen underneath keeps its width, full
width covers the work area, and below 920px it is full screen. Escape closes it
unless a dialog above it owns the key, and focus returns to where it was. Pages
come from `/docs/<page>.md` and search from `/docs/search`, through plain
`fetch`, never `apiFetch`: a 401 there means a private page, not a lost
session, so it must not bring up the sign-in page. The browser sends the
sign-in cookie along, so somebody who is signed in reads private pages at the
same address. Only a 401 marked `X-Hatchdoor-Auth: required` counts: an unmarked one
came from a sign-in proxy in front of Hatchdoor and reads as a failed load
(#812). Links resolve against the page's own `/docs/` address and stay
inside Help; other links open in a new tab. Pages render through
`createManualMarkdownComponents`, so the manual looks like a note, and
through `hideComments`, so a comment is hidden in a page and in a search
excerpt the way it is on the note page (#573).

**Consumed dependencies:** the public manual routes (`src/handlers/docs.rs`),
`types.ts`'s `VaultSummary` (whose `activation`, `git`, `search` and `*_error`
codes `vaultConditionHelp` and `gitConsoleHelp` read, including ADR-30's
`managed_git_conflict`), the shared `test/fixtures/vaults.ts` builders (tests
only), `api/api.ts`'s `getToken`, `createManualMarkdownComponents` and
`lib/noteHeadings.ts`, `lib/noteComments.ts` and `lib/markdownSyntax.ts`
(`NOTE_SYNTAX_PLUGINS` for pages, `stripHighlights` for search excerpts, #572)
from Note reading and rendering, and the icons in
`components/icons.tsx`. It also borrows other modules' CSS classes, so a change
there reaches Help: the Search dialog's result rows (`.search-results`,
`.search-group`, `.search-result--primary`, `.result-title`,
`.result-path-text`, `.result-snippet`), Note reading's `.note-body` prose
styles, and Shared UI's `.state-block` and `.icon-button`.

**Coordination paths:** `App.tsx` (mounts `HelpProvider` in `AppSession`, wires
the topbar, and passes `onOpenSetupChecklist` while signed in and not in demo
mode), `App.css`, `app/AppTopbar.tsx` (the `?` button on wide screens and
the first `…` menu item on phones), `features/signing-in/` (the Help links of its
pages) and `components/SignInPrompt.tsx` (its "How does this work?" and
"Help" links, #812). The contextual links (#423) sit in `App.tsx` (No Vaults Yet, Vaults
Unavailable and the registry recovery screens), `startup/StartupGate.tsx` (the
model choice), `features/settings/SettingsPage.tsx` (each section head, and the
MCP writes row or its "Managed outside this page" entry) and
`features/settings/VaultSettingsIndex.tsx` (a Vault's condition line, its Git
console, and the index's recovery blocks), and
`features/settings/FolderPicker.tsx` (`folderOutsideMount`, #430, and
`newFolderRefused`, #494), each
passing a `CONTEXTUAL_HELP` entry and nothing else. The What's new pop-up
reads one entry without opening it: `usageReport.page` names the line its
usage report switch sits on (ADR-48), so renaming that page moves the switch.

**Invariants:** Help never fetches or shows Vault content, and calls no `/api/`
route; it needs no sign-in for a public page; a `base`
block renders as its
source. Heading ids inside Help carry a `help-` prefix so they never collide
with the note open underneath.

**Validation:** `npx vitest run src/features/help src/app/AppTopbar.test.tsx
src/App.startup-auth.test.tsx src/App.startup-workspace-states.test.tsx
src/startup src/features/settings`, then full frontend checks.

### What's new pop-up

**Status:** Added by #418 (ADR-42).

**Kind:** product capability.

**Owned paths:**

- `frontend/src/features/whats-new/index.ts`
- `frontend/src/features/whats-new/WhatsNew.tsx`
- `frontend/src/features/whats-new/whatsNew.ts`
- `frontend/src/features/whats-new/whats-new.css`

Feature tests:

- `frontend/src/features/whats-new/WhatsNew.test.tsx`
- `frontend/src/features/whats-new/whatsNew.test.ts`
- `frontend/src/App.whats-new.test.tsx`

**Public contract:** `frontend/src/features/whats-new/index.ts` exports only
`WhatsNew`, a component with no props. Mounted once, it reads
`GET /api/v1/whats-new` and shows nothing or one centred dialog (the #418
resolution). The browser remembers the last version it dismissed What's new
for under the `localStorage` key `hatchdoor_whats_new_seen`, as a base version
(`2.8.0`, never the ` (dev …)` suffix). CSS is integrated through the `App.css`
stylesheet aggregation seam.

**Behaviour:** the server lists every release up to the running version; the
ones shown are those newer than the stored version, or with none stored newer
than `previous_version`, newest first (#582), and nothing when neither is a
version. Action-needed items from every
listed release are pinned in one box at the top, each tagged with its version;
each release then lists its other items. A highlight's link and "Full
changelog" open Help through `useHelp()`; Help sits above the dialog, which
moves left of it and stays unseen. "Got it" or Escape marks the running version
seen; with Help open, Escape closes Help first. Nothing shows on a fresh
install, when nothing is new, when the request fails, or when `localStorage`
throws, since a dismissal that cannot be remembered would bring it back on
every load. Highlight text renders as inline Markdown only. One line carries
a switch (ADR-48): the highlight of release 2.8.1 that links to the Usage
report page shows `HATCHDOOR_USAGE_REPORT_ENABLED` as on or off, read from
`GET /api/settings` only when that line is on screen, and a click sends one
`PATCH /api/settings` for that key alone and leaves the dialog open. A key
the configuration file holds shows as locked, and the line shows without a
switch when the setting cannot be read. `src/handlers/whats_new.rs` holds
the other side: its test `the_2_8_1_section_carries_the_usage_report_line`
fails a 2.8.1 section that lacks that line.

**Consumed dependencies:** the What's new endpoint (`src/handlers/whats_new.rs`)
through `api/api.ts`'s `apiFetch`, `useHelp()` from the Help reader, and
Shared UI's `UiButton`. For the usage report switch: the settings HTTP
contract (the same requests Settings sends, unchanged), Settings' public
entry `features/settings/index.ts` (`patchSettings`), and the Help reader's
`CONTEXTUAL_HELP`, whose `usageReport.page` names the line. It borrows the
shell's `.modal-backdrop` and `.modal-panel`, Help's `.help-eyebrow` and
`.help-link`, and Settings' `.settings-toggle`, and sits beside
Help by matching `.help-panel`'s width and staying under its layer, so a
change to any of those reaches it.

**Coordination paths:** `App.tsx` (mounts it inside the startup gate's
children in `AppSession`, signed in and never in demo mode) and `App.css`.

**Invariants:** never shown in demo mode or on a fresh install; a storage
failure never throws and never shows the dialog; the usage report switch
shows on the 2.8.1 line only and never changes the setting without a click.

**Validation:** `npx vitest run src/features/whats-new
src/App.whats-new.test.tsx`, then full frontend checks.

### Update banner

**Status:** Added by #425 (ADR-39).

**Kind:** product capability.

**Owned paths:**

- `frontend/src/features/update-banner/index.ts`
- `frontend/src/features/update-banner/UpdateBanner.tsx`
- `frontend/src/features/update-banner/updateBanner.ts`

Feature tests:

- `frontend/src/features/update-banner/UpdateBanner.test.tsx`

**Public contract:** `frontend/src/features/update-banner/index.ts` exports
only `UpdateBanner`, a component with no props. Mounted once, it reads the
`update_check` field of `GET /api/settings` and shows nothing or one line in
the shell's notice strip: "Hatchdoor <version> is available", a "What's new"
link to the release page in a new tab and a "How to upgrade" link that opens
Help at `CONTEXTUAL_HELP.upgrade`. The browser remembers the last version it
dismissed under the `localStorage` key `hatchdoor_update_dismissed`; a later
version shows again. It borrows the shell's `.write-notice` styles and Help's
`.help-link`, so it needs no stylesheet of its own.

**Behaviour:** nothing shows when the check is off, found nothing newer, or
the request fails. Blocked storage still dismisses for the visit and forgets
it at the next load.

**Consumed dependencies:** the settings endpoint through `api/api.ts`'s
`apiFetch`, `lib/storage.ts`'s safe accessors, and `useHelp()` and
`CONTEXTUAL_HELP` from the Help reader.

**Coordination paths:** `App.tsx` (mounts it above the notice strip in
`VaultWorkspace` while `settingsEnabled`, so never in demo mode and never
before discovery has said whether this is a demo).

**Invariants:** never shown in demo mode; the link it opens in a new tab is
always the server-built GitHub release page.

**Validation:** `npx vitest run src/features/update-banner`, then full
frontend checks.

### First-run checklist

**Status:** Added by #419 (the #416 resolution, section C).

**Kind:** product capability.

**Owned paths:**

- `frontend/src/features/first-run/index.ts`
- `frontend/src/features/first-run/FirstRunChecklist.tsx`
- `frontend/src/features/first-run/firstRun.ts`
- `frontend/src/features/first-run/first-run.css`

Feature tests:

- `frontend/src/features/first-run/FirstRunChecklist.test.tsx`
- `frontend/src/features/first-run/firstRun.test.ts`
- `frontend/src/App.first-run.test.tsx`

**Public contract:** `frontend/src/features/first-run/index.ts` is the only
public entry point. `FirstRunChecklist` (props `vaults`, `onVaultCreated`,
`onAddGitVault`, `onOpenSearch`) is the checklist page. `shouldShowFirstRun`
decides whether it replaces the note pane's empty screen, `fetchFreshInstall`
reads `fresh_install` from `GET /api/v1/whats-new`, `useFirstRunState` returns
what this browser remembers, `reopenFirstRun` is Help's entry, and
`recordSearchResults(query, count)` is how a search that found something ticks
the last step. The browser remembers a dismissal under the `localStorage` key
`hatchdoor_first_run_dismissed` and the search that proved indexing under
`hatchdoor_first_run_search`. CSS is integrated through the `App.css`
stylesheet aggregation seam.

**Behaviour:** the page shows on a fresh install until closed, survives a
reload, and otherwise only after Help's "Setup checklist" entry reopens it for
the visit. Its four steps tick themselves from real state: a Vault exists
(step 1, adding one through Settings' `FolderPicker` and `createVault`, or
"Use a Git repository instead", which opens Add a Vault), the search model
(always done, chosen on the startup screen), an agent has connected while MCP
is on (step 3, polling `GET /api/settings` every 5 seconds while MCP is on and
no agent has connected), and a search in this browser found something (step
4). "Connect an agent" asks for a name for the key and the code from the phone
(#1042). `connectAgent` turns `HATCHDOOR_MCP_ENABLED` on when it is off, then
makes a key at read over every Vault for the person who is signed in, and
Agent keys UI's `KeyBlock` shows it once with what to paste. It leaves
`HATCHDOOR_MCP_WRITE_ENABLED` alone, since the key only reads, and says so when
the configuration file holds MCP off. An optional row toggles
`HATCHDOOR_UPDATE_CHECK_ENABLED`, off by default, and a second one below it
toggles `HATCHDOOR_USAGE_REPORT_ENABLED` (#479, ADR-45), also off by default;
each saves its own key alone, and a key the configuration file holds shows as
locked. Storage failures never throw:
a dismissal then holds for the visit only.

**Consumed dependencies:** `lib/nothingChanges.ts`, `api/api.ts`'s `apiFetch`, the settings HTTP
contract (the same requests Settings sends, unchanged), the What's new
endpoint's `fresh_install` (#424), the settings response's `last_agent`
(#426), Settings' public entry `features/settings/index.ts` (`FolderPicker`,
`createVault`, `folderSource`, `formatWhen` and `patchSettings`), Agent keys UI
(`makeKey`, `KeyBlock`), Signing in's proof, the Vault collection client's
`fetchRegistryRevision`, `lib/storage.ts`'s safe accessors,
and the Help reader's `ContextualHelpLink` and `CONTEXTUAL_HELP`. It borrows
Settings' `.settings-btn`, `.settings-row`, `.settings-segmented`,
`.settings-notice`, `.settings-toggle` and `.folder-picker-*` styles and Help's
`.help-link`, so a change there reaches it.

**Coordination paths:** `App.tsx` (renders it on the `/` route in place of
the zero-Vault and empty states while `shouldShowFirstRun` holds and
`settingsEnabled`, reads `fresh_install`, records a search that found
something, and passes `onOpenSetupChecklist` to `HelpProvider`), `App.css`,
and the Help reader's `HelpProvider.tsx`/`HelpPanel.tsx` (the entry).

**Invariants:** never shown in demo mode and never shown on its own to an
upgraded install; the key the checklist makes only reads, and it never turns MCP writes on; the usage
report switch is never on by default and never follows the update-check
switch; the
key is never stored in the browser; a storage failure never breaks the
app.

**Validation:** `npx vitest run src/features/first-run
src/App.first-run.test.tsx src/features/settings src/features/help
src/App.startup-workspace-states.test.tsx`, then full frontend checks.

### Note reading and rendering

**Kind:** product capability.

**Owned paths:**

- `frontend/src/components/NotePage.tsx`
- `frontend/src/components/note-page/NoteEmbed.tsx`
- `frontend/src/components/note-page/NoteFiles.tsx`
- `frontend/src/components/note-page/NotePreview.tsx`
- `frontend/src/components/note-page/MissingLink.tsx`
- `frontend/src/components/note-page/PdfPreview.tsx`
- `frontend/src/components/note-page/RendererComponents.tsx`
- `frontend/src/components/note-page/SavedQueryBlock.tsx`
- `frontend/src/components/note-page/dom.ts`
- `frontend/src/components/note-page/markdownLinks.ts`
- `frontend/src/components/note-page/missingLinks.ts`
- `frontend/src/components/note-page/noteEmbeds.ts`
- `frontend/src/components/note-page/noteTree.ts`
- `frontend/src/components/note-page/paragraphs.ts`
- `frontend/src/components/note-page/renderers.tsx`
- `frontend/src/components/note-page/savedQueries.ts`
- `frontend/src/components/note-page/sections.tsx`
- `frontend/src/components/note-page/text.ts`
- `frontend/src/components/note-page/wikilinks.ts`
- `frontend/src/lib/markdown.ts`
- `frontend/src/lib/markdownSyntax.ts`
- `frontend/src/lib/noteComments.ts`
- `frontend/src/lib/noteHeadings.ts`
- `frontend/src/lib/noteSearch.ts`
- `frontend/src/noteEnhancements.css`
- `frontend/src/styles/note-content.css`

**Public contract:** `NotePage`, note preview/rendering behavior, safe asset and
wikilink resolution — `useResolvedWikilinks` now sends embed and PDF targets to
`resolve-batch` as `asset_targets` alongside the note's own path and rewrites
them to a Markdown link or image that names the file by its path as written
(#158, #970), which `NoteFiles.tsx` turns into the address when it draws it, keeping the note-relative
reading as the fallback for anything unresolved, including the first render
before the batch returns; its asset cache is keyed by note path as well as
target, because the same filename in notes at two depths can be two files,
and so is its wikilink cache, because a tie between namesakes goes to the
one nearest the linking note (#626); it
also sends Markdown note links (ADR-28, found by `markdownLinks.ts`, which
skips code, images and wikilinks and, like the server's `note_link_target`,
takes a destination ending `.md` in any case, #675) as `note_link_targets` and rewrites each
destination to the same note route, archived route or `/__missing__/` form a
wikilink gets, so `renderers.tsx` needs no branch for them. `missingLinks.ts`
(#851) owns the `/__missing__/` address, which carries the link as written and
its form, and `newNoteFromLink`, the folder and name of the note a missing
link asks for, or nothing for a file. `renderers.tsx` draws such an address
with `MissingLink.tsx`: a button where `NotePage` provides a
`MissingLinkContext` value (writing on and the Vault writable), marked but
inert everywhere else, the Source preview included. A done task's own text goes
in a `.task-done` span (#852), so its strike leaves the items under it alone. The
live editor repeats this view's `.note-body` rules: a change to one, or to a
margin, needs its twin under `.live-editor` or in `live-editor/readingLook.ts`.
A link inside an embed is read
from the embedded note's folder. Opening one asks the
server again first (`findLinkedNote`), so a note that has appeared since opens
instead, and a server that cannot answer gets a notice, never a new note. With
no such note, `NotePage` calls its `onCreateNoteFromLink` prop, which `App.tsx`
takes from `hooks/useCreateFromLink.ts` (Note editing). `forgetResolvedTargets` also makes `useResolvedWikilinks` ask again
for the note on screen, through the `revision` it returns. Markdown paths to
a file go out as `asset_targets` too (#907): `findMarkdownFilePaths` collects
them, decoded once by `markdownFileReadings`, and reads more than the page draws.
The hook returns the answers as `assets`, and whatever renders `resolved` wraps
it in `ResolvedAssetsContext`. `NoteFiles.tsx` draws a picture and a link to a
PDF or a canvas from them through `markdownAssetHref`, from the note's folder where nothing
answered, so every form the server resolves works: root-anchored, bare-name,
reference-style, in a wrapped link. The Markdown itself keeps these paths as
written, and a wikilink's path goes into it as a path (#970), because a
rewritten line
can be code or plain text on the page. `noteTree.ts` holds the parser the page
draws from (`parseNoteTree`) and `readNoteSpans`, which finds the code, math and
HTML in a note, so `rewriteWikilinks` leaves them as written, and where the
destination of every link and definition stands, which is what
`findMarkdownNoteLinks` reads (#997). A path is looked up decoded and
then as written, and `noteUrlTransform` lets one with a `:` past
`react-markdown`'s protocol check. A Markdown link to any other file is not
looked up, and `asset_reach.rs` (Vault mutation) follows links by the same rule,
so the two change together. The hook splits its question at the server's 200
targets a request. `resolveAssetTargets` is the uncached form the
editor asks when choosing a `shortest` attachment path, and
`findNoteAtPath` (#627) answers, uncached, which slug the note at one exact
Vault-relative path has now, for the note page's moved-slug check;
`resolveNoteTargets` (#544) answers wikilink targets alone from the same
cache the hook fills, one `resolve-batch` per call, for the live editor's
links. In both, a link to a part of its own note, `[[#Heading]]`, is asked as
that note's path, or as one Markdown note link when no wikilink can hold the
path (#982), and `cachedAssetHref` (#544) gives one embed target, in its
wikilink or Markdown form, the href the rendered body would draw now, the server's path once the hook's batch has
filled the cache and the note-relative reading before, for the editor's image
and PDF widgets. A link or an embed whose target ends in `.canvas` (#579,
ADR-53) is treated as a file like a PDF link: it goes out as an asset target
only and is rewritten to a plain link to the file, which downloads
it, never to an image. A note embed (#573), `![[Other note]]`, goes out as a
note target as well as an asset target (PDF embeds aside) and is rewritten to
an `/__embed__/<slug>[?archived]#<anchor>` link (`noteEmbedHref`,
`note-page/noteEmbeds.ts`, #699) when its
name reads as a note (`.md` or no extension) or no file answered to it; one
that reads as a note and resolved as neither gets the `/__missing__/` link.
`createNoteMarkdownComponents` draws that link as `NoteEmbed`
(`note-page/NoteEmbed.tsx`), which reads the note through the same
`GET .../notes/{slug}` the page uses, again whenever the collection revision
moves, and renders its body (frontmatter and comments out) with the same
syntax plugins, saved-query evaluation and components, in a `.note-embed`
frame naming and linking the source. `remarkSelectEmbed` keeps the heading's
section (to the next heading of the same or a higher level, by
`extractMarkdownHeadings` ids) or the block whose `remarkBlockIds` anchor
matches, a list item wrapped in a list of its own, on the whole parsed note
so every node keeps its file line. `selectEmbed` decides first, on its own
parse, whether the heading or block exists. `NoteEmbedContext` carries the
Vault, the chain of notes an embed sits inside (the page's own slug first,
given by `NotePage` and by `NotePreview` when passed `slug`) and the
revision; an embed of a note already in the chain, more than
`MAX_EMBED_DEPTH` (3) levels down, of another Vault, outside any context (`mayEmbed`), or
whose read fails or names no such heading or block draws the plain note
link instead (`data-note-embed-fallback`). Embedded content is rendered with
`{ embedded: true }` and `rehypeDropIds`, so no element in it, footnotes
included, carries an id and a fragment jump never lands inside an embed;
a section or block embed keeps the note's link reference and footnote
definitions. A paragraph holding an embed is split around it, and a
callout line holding one draws as a `div`, since the frame is a block. The
live editor and the Help reader draw no embeds; the manual carries none.
`hideComments` (`lib/noteComments.ts`, #573) removes `%%` and HTML comments
from the body before the reading view, the source-mode preview, the table
of contents and the Help reader see it, line-count preserving like `rewriteWikilinks`, by the
link preview's `strip_comments` rule (shared cases in
`lib/noteComments.cases.json`, run by both test suites) except that code,
math and a whole-line `hatchdoor-query` marker are kept; the search dialog's
snippets consume it too. The live editor still shows comments.
`NOTE_SYNTAX_PLUGINS` (`lib/markdownSyntax.ts`, #572) is the one list of
remark syntax plugins (GFM, math, highlights, block ids) that the reading view, the
source-mode preview and the Help reader all render with; a view adds its own
steps after it rather than keeping a copy. Its `remarkHighlight` reads
Obsidian's `==text==` as a parser construct by the live editor's rule (an
exact pair of signs, emphasis flanking, closed within its paragraph) and renders
it as `<mark class="note-highlight">`, so code, math and escaped signs keep
theirs; one of Obsidian's six colour emoji (`HIGHLIGHT_COLOURS`,
`highlightColourMarker`, #577) written straight after the opening signs adds
`note-highlight-<colour>` and is taken out of the drawn text, never the
file; `stripHighlights` drops the signs, and such an emoji with them, from
plain-text excerpts, parsing them with `NOTE_SYNTAX_PLUGINS`' extensions so
code, math and bare URLs keep theirs, for the search dialog's snippets, the
Help reader's search excerpts and `extractMarkdownHeadings`' outline text
(#782), which keeps a heading that would be left empty as written. The
`noteHeadings` and `markdownSyntax` imports of each other are used only inside
functions, so neither may be called at module load. Its `remarkBlockIds` (#578) is what reads Obsidian's block ids, on
the parsed tree and not the text, so a `^id` in code or math is left alone and
no line moves: a ` ^id` closing a paragraph, a list item's own line or a quote,
or a `^id` alone on a line under a paragraph, a quote or a table, is taken out
of the tree and the block gets the anchor `^id` (`blockAnchorId` in
`lib/noteHeadings.ts`) as its element id, on the `li` for a list item and on
whichever element `CalloutOrQuote` draws for a quote, which also moves an id
from the first paragraph it takes apart onto that paragraph's last line; a
heading only loses the text. The caret stays in the anchor and `slugifyHeading` never emits one, so a
block and a heading of the same name are two elements. `fragmentAnchor` turns
a link's fragment into its anchor (`^id` for a block, the slug for a heading)
and `wikilinkAnchor` (`note-page/wikilinks.ts`) does it for a whole wikilink
target; the reading view's links, Markdown note links and the live editor's
link opening all go through them, so `[[Note#^id]]` and `[x](Note.md#^id)`
carry `#^id` and `NotePage`'s fragment jump lands on the block as it does on a
heading. `createManualMarkdownComponents` takes a `blockAnchor` mapping so the
Help reader can prefix block ids the way it prefixes heading ids. The live
editor has no block anchors: a block link opened into it lands at the top.
`NotePage.highlight.test.tsx` reads the editor's two toolbars'
sources and fails when a button wraps text in a delimiter the reading view
does not draw. The contract
also covers heading/search-hit navigation, Markdown transformations,
note navigation/rendering behavior, the reading view's component map produced by
`createNoteMarkdownComponents`, the **Reading** toggle on the note (#541:
`NotePage` shows the live editor on a writable Vault unless the browser's
remembered `hatchdoor.noteReadingView` says otherwise, and the rendered page
always on a read-only or demo Vault; headings and search hits are scrolled to
through the editor's handle when it is mounted; Reading's matches are counted
again whenever its body comes on screen or any part of it is drawn afresh, the bar shows the
count of the view on screen, and the landing on the first match runs once per
arrival, in either view, never on a recount, an edit or a change of view, #884,
#972), the Vault-free `createManualMarkdownComponents`
(#417: the same callouts, code, tables and headings, a `base` block shown as
its source, no Vault endpoint, and links left to the caller's `renderLink`),
consumed by the Help reader, the paragraph marker `CalloutOrQuote` uses to
recognise its own first child, and the soft-break splitter that reconstructs one
source line per rendered line for the two unit types addressed per line.
A note link in a rendered body is a router navigation, not a browser one:
`createNoteMarkdownComponents` emits `Link` for any href on the note route
(`isNoteRoutePath` in `lib/notePath.ts` owns that grammar, shared with the
explorer's active-path highlighting) and for the archived-note branch, so
following one repaints the note pane alone instead of remounting the app and
rebuilding every Vault tree. Every other href keeps a bare anchor on purpose:
asset and PDF URLs under `/api`, in-page fragments, and external links, where
handing the click to the browser is what the click means. Following a note
link therefore no longer lets the browser resolve a `#heading` fragment, so
`NotePage` makes that jump itself, once per history entry, gated on the body
having settled onto the note the URL names and on the heading being on screen,
or, while the live editor holds the body, on the heading being one of the
note's own lines (#544), which the editor then scrolls to.
That last check runs on every commit rather than on a dependency list: the
order in which the note's fetch, its wikilink resolution and its render land
differs between a cold visit and a warm one, and a subset of them named as
deps makes the jump stop happening whenever the order shifts.

A fenced `base` block is a saved query (#275, ADR-21). `createNoteMarkdownComponents`
renders it as `SavedQueryBlock` (`note-page/SavedQueryBlock.tsx`), which draws
the table the server computed, inside the Table section's `.table-wrap`, with
the first `file.name` or `file.basename` cell (else the first cell) linking to
the row's note. `NotePage` fetches `GET .../notes/{slug}/saved-queries` through
`useSavedQueries` (`note-page/savedQueries.ts`) for the reading view and the
live editor alike (#544: the editor's `base` widget renders `SavedQueryBlock`
under a `SavedQueryProvider` given the body on disk, so a block being edited
matches no result until its save lands), not while source mode is open, and
only when the note holds a
`base` fence, again whenever its content hash changes or the collection revision
moves past the one its loaded results were evaluated at, and hands the results down through `SavedQueryProvider`. Each block finds its
result by its position among the note's `base` fences, cross-checked against
its source text, so two identical blocks keep their own outcomes. Refused,
stopped, empty, loading and failed states each render a distinct line inside
the frame, and ignored presentation instructions and the block's own marker
problems render as notes under it. Each column heading re-sorts that table
alone, in component state only: nothing is written or sent, and a reload
forgets it (#276). The note read is untouched: it still returns only the Markdown. The
editor preview has no provider and shows the definition as code, because it
renders unsaved text and only the file on disk is evaluated.
`remarkHideQueryMarkers` drops a `<!-- hatchdoor-query: name -->` marker that
names the `base` block after it from the syntax tree on the note page and in
the preview, and turns one with no block after it into a
`hatchdoor-orphaned-marker` element, which `OrphanedMarkerNotice` fills with the
server's `orphaned` notice where the marker sits. `useSavedQueries` also fetches
for a note holding only a marker, so that notice can arrive. Every other piece of raw
HTML renders exactly as before, and no other node moves, so line-addressed
inline editing is unaffected.

A TOC click, mobile heading jump, or search deep link arms `NotePage`'s
`tailArmed` state, rendered as `data-tail` on the article; `styles/note-content.css`
reads it to add trailing scroll space only for that jump, so a heading near the
end of a note can reach the top of the pane. It resets when the note changes
and otherwise stays armed for the rest of the visit, since removing the space
would clamp `scrollTop` and pull the heading back down. A return by Back or
Forward to a place that was read with the space arms it again (#855).

`NotePage` exports `NotePlace` and `NotePlaceHandle` (#855): through its
`placeRef` prop the shell reads the reader's place in the live editor and gives
it back, and is told `loading` while the note is being read and `no-editor` in
Reading, in Source or after a failed read. It also owns which match of a search
the reader is on, handed to the live editor as `currentHit` and marked by
the page itself in Reading: it stays while the text changes and over a change of
view, as a number within that view's count, and starts over on arrival (#884).
Its `landedEntriesRef` prop is a set the shell keeps of the history entries whose
search has had its landing: coming back to one is a return, so the page does not
land again and the shell gives the place back (#972). A new entry in the same
note, as when a result is picked again, starts with the place of the one before
it, which was the top if it never scrolled. The reader's first press, key or scroll after a landing ends the arrival
for both views.

`NotePage` takes the Layout setting's `noteWidth` (#698) from the shell and
renders it as `data-note-width` on `.note-page-layout`; `styles/note-content.css`
reads it to set `--note-measure` from `base.css`'s `--note-measure-default`
(38rem) or `--note-measure-wide` (48rem, not in Source's 1120px column), or,
for `full`, to drop the layout's `max-width` in every view. Help's manual is
drawn outside this layout and keeps the default measure.
A note whose first heading is an H1 equal to its title, with nothing but
blank lines before it, keeps that heading in the file and the DOM but does
not draw or list it (#530): `lib/noteHeadings.ts`'s `duplicateTitleHeadingLine`
names the line, `createNoteMarkdownComponents`' `hiddenHeadingLine` option
renders it `hidden`. In Reading and Editing, `dom.ts` tracks the
current heading by rendered position or the editor's top line (#861).
The shell and both local lists identify it by source line, because
different headings can share an anchor. Reading uses `data-outline-line`
on the note's own listed headings.
`dom.ts` reveals its row within the desktop list and phone sheet without
scrolling the note. Both tables of contents list `visibleHeadings`,
which `NotePage` also reports through `onHeadingsChange` for the shell's
phone chip. `NoteLinksPanel` renders after the body in §05's section-head
grammar, and neither it nor `NoteProperties` renders while the editor is
open. Properties start folded at every width and remember the phone's answer
under its own key (`<key>.mobile`, read through `hooks/useIsMobile.ts`).
`NoteTocMobile` shows only between 921 and 1160px, where the TOC column is
gone but the topbar is still the wide one. The inline-editing notice waits
for `settling`, since the mapping is judged against the previous document
until then. `NoteProperties` (`note-page/sections.tsx`) takes an optional `vaultName`
(#140): a synthetic, non-editable leading `Vault` row, shown whenever more than
one Vault is enabled regardless of scope — an exact read is never ambiguous
about its own Vault — including when the note carries no frontmatter at all,
which is the one case the grid renders with zero real properties. A note that
fails to load renders `StateBlock tone="error"` (#141) — the documented red
heading, not the plain empty shell "Note Unavailable" used to share with
"Not Found". It offers Try again only when the failed read is retryable; a
missing note and a failure the server calls final offer the way out alone
(#845). Try again has the server look at a missing folder before it reads, and
a refusal that may come from a folder that has just gone has it look once,
under the skeleton, before the page says why (#867). No Vault condition blocks a save before it is attempted (#372,
which removed #141's slot-driven write block): `SaveState` and the
`.write-notice` strip show `Not saving` only for a save the server actually
refused, from autosave's own status. `NotePage`'s `onTagSelect` prop is
`(tag, vaultId) => void` (#144): it wraps the raw `onTagSelect={tag =>
onTagSelect(tag, vaultId)}` when calling `<NoteProperties>`, handing Search
this note's own Vault id so a tag tap pre-selects it in the dialog's filter
— tags are per-Vault vocabularies. `NoteProperties`'s own prop to
`TagChips` is untouched. `NotePage` also reads a `?restoreEdit=1` query
param (#151): held-draft recovery in Settings seeds this note's ordinary
`lib/writeDrafts.ts` draft slot, navigates here with the marker, and
`NotePage` opens the editor the same way its own Edit button would (calling
the same `startEditing`, which reads that draft unless text typed in place is
not saved yet), then strips the marker via
a `replace` navigation so a refresh does not reopen it. Independently, a
dismissible (per view, not persisted — it returns on every load until the
last held draft is dealt with) notice above the note body names any drafts
`lib/writeDrafts.ts`'s `listHeldDrafts` reports and links to Settings;
ordinary post-#137 per-note draft recovery is unaffected. That notice is
additionally suppressed whenever `demoMode` is true (#152), regardless of
`listHeldDrafts`: it names and links to a Settings surface withheld from a
demo visitor entirely, and a pre-#137 held draft could in principle exist in
any browser profile a demo instance happens to be served from. The
`lib/writeDrafts.ts` draft now covers the live editor too (#330),
not source mode alone: one debounced writer takes `handleInlineChange`,
`handleInProgressChange` (text the editor holds that no save has seen) and source
mode's `draftContent`, captures which note a scheduled write belongs to so a
pending one cannot follow the page onto the next note, and forces the write out
synchronously on `pagehide`, on `visibilitychange` to hidden, and on unmount —
the window a closing tab or a service-worker auto-reload falls into. Because
the live editor is always open, recovery happens when the note lands: a draft naming the hash now on disk is the interrupted
write, so it goes back into the body and is handed to autosave to finish once
inline editing is actually enabled (not on the commit the note arrives on,
where wikilink resolution has not settled and autosave would swallow it); one
naming an older hash is not replayed, and a notice points at source mode, which
already knows how to show a stale draft against the current version. A refused
draft write raises its own `write-notice`. The same issue closes the revision
effect's blind spot: `inlineDirty` is cleared only by a save landing, so
once autosave has stopped on a refused save, the effect's
"probably our own write, wait for quiet" skip never ended and the page ignored
every later revision for the session. When no write of ours can be in flight
the bump is someone else's, so it sets `noteChangedOnDisk` — flagged, with its
own reading-view notice, rather than refetched, because refetching is what
would replace the unsaved text. A note's identity on the page is its
Vault-relative path, not the URL's slug (#627): a slug passes to a same-named
note earlier in path order (ADR-24). Every later read of the open note by slug
(the revision refresh, the reload after closing source mode, the conflict
reads behind Review, Save and reload-latest) goes through `ownNoteOrMoved`,
which drops a read naming another file and sets `noteMoved` instead; every
save sends the opened path, the draft writer files under it, and a
`note_moved` refusal sets the same flag. While it is set autosave is disabled
and `note-page/wikilinks.ts`'s `findNoteAtPath` asks the server who is at the
opened path now (a root-anchored `note_link_targets` entry of `resolve-batch`,
which resolves by path alone, ignoring case and Unicode form): another slug
there means the slug changed hands, so the conflict and error strip gives way
to one notice that this address opens a different note, with an **Open it**
button to that slug; nobody there, or this same slug matched only loosely,
means the note was moved, renamed or deleted outside the page, which the page
cannot tell from a namesake inheriting the slug, so a second notice asks, and
its **Open what is here now** opens the address as a fresh visit: the page
writes out its draft, drops autosave's unsent edits (`useNoteAutosave`'s
`discard`), moves the old path's draft to the held-draft store
(`lib/writeDrafts.ts`'s `holdNoteDraft`, restorable from Settings as a note at
that path) and bumps a visit counter that is part of the note key, so every
per-note reset runs as on navigation, and the autosave `noteId` with it, so
no save of the old file is taken over. A lookup that could not be made shows
the first notice with **Try again**. A Rename, Move or Archive made in the app
leaves `useNoteActions`' `NoteMovedHere` router state (`{movedFrom, movedTo}`),
which the page accepts as its own note's new path without asking, once, and
then replaces out of the history entry. The explorer tree is not asked: it
serves the index snapshot, which can lag a new note by minutes. Because the
route reuses the page, a key change also writes any debounced draft out at
once, inline draft recovery waits for the read made under the new key, and
autosave is resumed, so a save refused on one note does not leave the next
unsaved. The editor going away commits its last text while the address already
names the next note (#901). The draft writer's target therefore stays on the
note left for as long as the page still holds it, and autosave's `noteId` moves
only with the visit. A property's field is under the same rule (#974): React
reports no blur for a field it removes, so `PropertyInput` commits a changed
value from a layout effect's cleanup, and `NoteProperties` is keyed by the note
key so that this runs in the render that changes the note. On `beforeunload`,
`pagehide` and a hidden tab the page asks the open field for its value
(through the function that `NoteProperties`' `onFieldOpen` gave it), from listeners registered ahead of its own others and
autosave's, since Chrome runs them in that order whatever their capture flag,
and the field stays open; `onChange`'s `fieldOpen` says so, and the
page then lets autosave's idle pause hold it, which its unload send picks up.
`onFieldOpen(null)` says that the field closed: when writing ended meanwhile and
nothing is unsaved, the reading view shows at once (#1071).
The page puts a property edit over the editor's newest body, not over `note`'s.
When the slug names no note, by a save or a read refused with `note_not_found`,
`addressEmpty` asks the same `findNoteAtPath` lookup (#974): another slug gives the
**Open it** notice, no note gives one that says so with no **Try again** and
stops the clock's retries, and no answer keeps the generic notice, where Source
says so and offers another look. The next revision that finds a note at the
address sends text typed in place again, or clears Source's notice. The reason
for a refusal can be over before the refusal arrives, so `handleSavingEnded` looks
once for itself (#1071). After `vault_not_found` or `vault_access_too_low` it asks
`write-capabilities`. When the page may save, text typed in place is sent again and
Source's notice goes; when the other of the two reasons stands by then, the notice
says that one. When nobody can say, text typed in place is sent all the same, once
Source is closed, and the clock's retries go on. These two share one look, until the
next revision, change of write mode or note. When a revision or a change of write mode
comes while the answer is out and settles nothing, the page asks again. After `note_not_found` Source reads the
note again, as the lookup does when it finds the note at its own slug, and text typed
in place is left to the clock. Only the errors in `SAVING_ENDED_ERRORS` go this way.
Closing Source without saving throws away no unsaved text typed in place, nor its
draft, and sends what autosave kept while it was off. Source
beside the page's own saves (#990): it opens on unsaved text typed in place
rather than on a stored draft, its base hash follows a save only over the hash
that save replaced, its Save and its look at the disk wait for a save still
out, and a draft this visit wrote or restored goes once the page holds nothing
newer than the Vault. What the Vault is known to hold is `savedContentRef`,
set by a read or a save that landed, and null while a save is unanswered or
after one failed without a refusal (`writeApi.ts`'s `isRefusedWrite`, any 4xx);
a refused Source save puts it back, except after a conflict over the same text
(#1000).
Text no different from it gets no draft, and Source's Reload latest replaces it.
A change on disk or a review that finds the text Source shows takes that version
over in silence (`tookSameText`), unless other text typed in place still waits
(#1010). `copyGone` is set when `guardDraft` tells that another tab saved the text
or that the reader discarded the copy or cleared the browser's storage, until a
draft is written or restored, so a notice promises a copy only while there is one.
Cancel and leaving drop only a draft of this visit; another tab's stays, and
moves to the held-draft store when a draft this page writes needs its slot
(#1006).
A stored draft that equals the note as read is cleared when the note lands.
Every read that can put text in the body goes through `loadNote`. After the
first answer for a visit, one leaves the body alone once the page has text of its
own (#1008): an edit, a restored draft or a Source save since the read was asked
for, or text not saved yet. A refresh also does while Source is open or the caret
is in the note. Such an answer still gives the note's path and slug, and
everything but the text when it is the version the page is based on, and a
version this page did not write is flagged until a later read puts it on screen.
An answer to a read asked for before one the page took is dropped. A draft goes
along to a new path. A page whose address another file took asks
again with each revision, and sends its unsaved text once it has its note back.
On leaving the page of a note that is gone, or when the refusal comes after leaving, its draft
goes to the held-draft store; so does the draft of a note whose address
another file took (`note_moved`) when no new address is known. `NotePage`'s
`Vault` property row (`NoteProperties`'s `vaultName`, above) is a name only
— it carries no condition slot, so #152's demo-mode amber clamp has nothing
to touch there. `handleSave`'s catch and the live editor's `onUploadError`
both take the optional `onDemoRefusal` prop (#152, Note editing and
vault actions), checked first — `handleSave` falls back to its existing
`ConflictError`/generic-error branches on a miss, the upload to its
generic `onWriteNotice` fallback.

**Consumed dependencies:** API/auth helpers, router state, Markdown/rendering
libraries, shared types/UI, note editing (including its held-draft recovery
model, #151), and `app/vaultSlotLogic.ts`'s `noteInSyncConflict` (Application
shell and navigation, ADR-30), `readFailureSentence` (#845),
`failedOnMissingFolder`, `folderMayHaveGone` and `vaultBehindFailure`, and the Vault collection
client's `recheckVault` (#867), and `app/LeaveGuard.tsx` with
`hooks/useRunningSave.ts` for Source's unsaved text (#844, #973). Undo is the live editor's own (CodeMirror
history), so the page keeps no document history and no undo listener.

**Coordination paths:** `App.tsx`, `types.ts`, `app/vaultSlotLogic.ts`,
note/link/resolve/download handlers, `NoteEditor.tsx`,
`features/settings/UnsavedDrafts.tsx` (the `?restoreEdit=1` contract), Search
query navigation, shared and responsive CSS.

**Invariants:** vault Markdown remains the rendered source; vault content is
data rather than trusted executable instructions; asset URLs retain auth and
path safety; **the reading view never writes**: it renders the note's text and toggles
nothing, every edit going through the live editor or source mode; a callout
body is rebuilt line by line rather than passed through, so no interior line
is dropped while splitting. The note body never waits for the links read (#361): the note
page fetches the note and its links at once, drops the skeleton when the note
lands, and fills the links panel when its read settles, so a failed links read
hides only the panel.

`onActiveNoteChange` reports a note only under the address it was read for, and
`null` once the page has rendered a new address and until its note is read, so
the Vault and the note in one `ActiveNoteMeta` always come from the same read
(#871). `App.tsx` files that report in Recently viewed and as the last note
opened, overall and per Vault.

**Validation:** note-page unit tests, `NotePage.test.tsx` (saving through every
Vault condition, read escalation), `NotePage.place.test.tsx` (#855, #884, #985),
`NotePage.draft-target.test.tsx` (text typed just before leaving a note, #901),
`NotePage.property-leave.test.tsx` and `NotePage.gone.test.tsx` (a property
typed just before leaving, and typing in a deleted note, #974, and saving that
stops or starts again, #1071),
`NotePage.source-base.test.tsx` (Source beside the page's own saves, #990, and
which text gets a draft, #1000, with uploads, tabs and saves that come late,
#1006, reads that do, #1008, and text another tab saved already, #1010),
`App.scope-note-restore.test.tsx` (the open
note's report across Vaults, #871), `NotePage.body-links.test.tsx` (in-body link routing and the
fragment jump, in the reading view and from the live editor's wikilinks),
`wikilinks.hook.test.ts` (`resolveNoteTargets`), `markdownLinks.cases.json`
(read by `markdownLinks.test.ts` and by `cargo test markdown_links`, so a change
to it runs both, #997), `wikilinks.cases.json` (the same with `wikilinks.test.ts`
and `cargo test wikilinks`, #1004), `NotePage.comments.test.tsx` and
`noteComments.test.ts` (comment hiding and note embeds, #573),
`NotePage.highlight.test.tsx` and `markdownSyntax.test.tsx` (highlights and the
editor-toolbar syntax check, #572), Markdown/heading/search/state tests,
`App.content-rendering.test.tsx`, `App.enhancements.test.tsx`,
`App.links-download.test.tsx`, and full frontend checks.

### Note editing and vault actions

**Kind:** product capability/adapter; safety-sensitive.

**Owned paths:**

- `frontend/src/api/writeApi.ts`
- `frontend/src/components/NoteEditor.tsx`
- `frontend/src/components/NoteActionsDialog.tsx`
- `frontend/src/components/WriteNotice.tsx`
- `frontend/src/hooks/useCreateFromLink.ts`
- `frontend/src/hooks/useNoteActions.ts`
- `frontend/src/hooks/useNoteAutosave.ts`
- `frontend/src/hooks/useWriteMode.ts`
- `frontend/src/lib/imageUpload.ts`
- `frontend/src/lib/sourceMap.ts`
- `frontend/src/lib/reloadGuard.ts`
- `frontend/src/lib/writeDrafts.ts`
- `frontend/src/lib/writePaths.ts`
- `frontend/src/components/note-page/live-editor/LiveEditor.tsx`
- `frontend/src/components/note-page/live-editor/KeyboardBar.tsx`
- `frontend/src/components/note-page/live-editor/WidgetPortals.tsx`
- `frontend/src/components/note-page/live-editor/callouts.ts`
- `frontend/src/components/note-page/live-editor/commands.ts`
- `frontend/src/components/note-page/live-editor/composeAside.ts`
- `frontend/src/components/note-page/live-editor/focusState.ts`
- `frontend/src/components/note-page/live-editor/highlightColours.ts`
- `frontend/src/components/note-page/live-editor/imageWidgets.ts`
- `frontend/src/components/note-page/live-editor/indentedCode.ts`
- `frontend/src/components/note-page/live-editor/linkBrackets.ts`
- `frontend/src/components/note-page/live-editor/menus.ts`
- `frontend/src/components/note-page/live-editor/missingNoteLinks.ts`
- `frontend/src/components/note-page/live-editor/noteLinks.ts`
- `frontend/src/components/note-page/live-editor/noteWikilinks.ts`
- `frontend/src/components/note-page/live-editor/place.ts`
- `frontend/src/components/note-page/live-editor/readingLook.ts`
- `frontend/src/components/note-page/live-editor/referenceLinks.ts`
- `frontend/src/components/note-page/live-editor/renderedBlocks.tsx`
- `frontend/src/components/note-page/live-editor/searchHighlight.ts`
- `frontend/src/components/note-page/live-editor/severalCarets.ts`
- `frontend/src/components/note-page/live-editor/tableCaret.ts`
- `frontend/src/components/note-page/live-editor/tableCells.ts`
- `frontend/src/components/note-page/live-editor/tableLinks.ts`
- `frontend/src/components/note-page/live-editor/tablePictures.ts`
- `frontend/src/components/note-page/live-editor/tableReferences.ts`
- `frontend/src/components/note-page/live-editor/tableSearchHits.ts`
- `frontend/src/components/note-page/live-editor/widgetPortals.ts`
- `frontend/src/components/note-page/live-editor/wikilinkSyntax.ts`
- `frontend/src/components/note-page/SaveState.tsx`
- `frontend/src/components/note-page/attachmentDrop.ts`
- `frontend/src/components/note-page/autocomplete.ts`
- `frontend/src/components/note-page/conflictDiff.ts`
- `frontend/src/components/note-page/frontmatter.ts`
- `frontend/src/components/note-page/linkStyle.ts`

**Public contract:** The live editor's `topLine("exact")` reports the line at
the pane edge for the outline (#861). The default keeps the jump margin
for switching views. Other contracts include write capability discovery and operations, editor/action
components (`NoteActionsDialog` hands focus back on close to whatever held it
when it opened, #648), note-action/write-mode hooks, local draft behavior, client path
validation, upload normalization, frontmatter editing, conflict display,
note-link autocomplete and attachment inserts written in the Vault's link
style (`linkStyle.ts`, ADR-33: `[[Title]]`/`![[path]]` in a wikilink Vault,
`[Title](path.md)`/`![](path)` in a Markdown one, with paths encoded as the
rename rewriter encodes them; a title no wikilink can hold, `fitsWikilink`, gets
the Markdown form in both, which also takes the place of a `!` typed before the
`[[`, `noteLinkStart`, #982), the live editor (#540, #541: `live-editor/`
holds one CodeMirror 6 view over the whole note body in the Obsidian Live
Preview manner, built on `@atomic-editor/editor`'s inline-preview, table and
wikilink extensions; `LiveEditor` is uncontrolled and reconciles `value` only
when it differs from its document, reports every change through `onChange`
for the idle flush and the draft and the document through `onCommit` on blur
or Escape, exposes `scrollToLine`/`scrollToHit`/`focus`/`blur` through its
handle (`scrollToHit` moves the caret to the match's line, selects nothing and
answers whether there was a match (#972);
the `currentHit` prop marks the current match with `.active-hit`, and
`searchHighlight.ts` marks a whole link, once, when a match is in a part of it
that is not drawn, #855), gives its place as a line, its text and its distance from
the pane's top (`place`, `returnTo`, in `place.ts`, #855), which `NotePage`
hands the shell through `placeRef` (when write access comes or goes, `NotePage`
itself takes the place of the view that leaves to the other one, by the bar's
match or the heading, #985), and owns the `[[` completion in the Vault's link style, the `/` menu,
both from one completion source listed ahead of the inline preview, so that
Enter reaches an open list first (#855),
the desktop-only selection toolbar (marks, then heading, bullet and to-do for
the line; held down while the find bar is open, and under its line where the
pane, which bounds every tooltip, has no room over it, #972), the touch keyboard bar,
CodeMirror's find and replace bar on `Ctrl+F` with Hatchdoor's wording set
through `EditorState.phrases`, the image widgets
under their lines, paste/drop attachment uploads and the `?q=` highlight;
undo is CodeMirror's own, so the page keeps no document history; #544: the
blocks the reading view renders render here too, from `renderedBlocks.tsx`,
a state field that replaces a `mermaid` fence, a `base` fence and a `$$`
or `$` formula with a widget while the caret is off their lines and draws a
`![[file.pdf]]` preview under its line, and from `callouts.ts`, which gives
a `> [!kind]` quote the reading view's `.callout-<kind>` accent per line and
draws the title in place of the marker; #577: `highlightColours.ts` gives a
`==🔴text==` the `live-editor-highlight-<colour>` class and hides the emoji
while the caret is off its line, looking again as the background parser
extends the tree (`caretAwareField`'s `refindOnParse`), and colours the
table widget's cell
highlights in the DOM, wrapping the emoji so the cell's text is unchanged;
#852: the editor draws a note as the reading view does, so the `.note-body`
rules in `note-content.css` have `.live-editor` twins there and
`readingLook.ts` puts the reading view's space, indents and list markers on
the lines in view, leaving callouts, fences, pictures and embeds as they
were; `wikilinkSyntax.ts` parses `[[Note|text]]` as a wikilink and not as a
link; #1004: `linkBrackets.ts` (`noteMarkdown`) is the editor's Markdown, whose
parser draws brackets as a link only where Reading does, so it reads the note's
definitions before each parse and drops the last tree when they are others;
`referenceLinks.ts` says where a link leads (`readLink`, `linkTarget`), hides the
label of `[text][label]` and opens it from its arrow, and `tableReferences.ts`
draws such links in table cells; `noteWikilinks.ts` draws and opens the
wikilinks of the text in the library's place, the ones Reading has
(`wikilinksIn`); `tableLinks.ts` draws the wikilinks in table cells in the DOM and opens
them through `onOpenNote`; `tableCells.ts` drops the table widget's rewrites of
the whole table with a transaction filter and writes the one cell typed in,
keeps a space typed at a cell's end, draws a cell again once the note has
moved on from it, and aligns the columns; #885: `tableSearchHits.ts` marks the
`?q=` matches in table cells with the CSS Custom Highlight API, over ranges it
places through `tableCells.ts` (`drawnTables`, `drawnParts`) and `tableLinks.ts`
(`rangeIn`), and changes nothing in a cell; `note-content.css` styles its two highlight names;
#971: `tableCells.ts` also answers a click in the widget's menu, and Tab and
Enter in a cell, before the widget does, with the change to the lines it is
about, reading the action from the menu's button, and lets a press on a link's
text in a cell place the caret; #981: it reads each row from after the quote's
or list's mark in front of it, which the widget takes for a cell, draws the
cells from that, hides the column too many (`hidden` on the `th` and `td`) and
gives a new row the mark of the line above it;
`tablePictures.ts` hides a picture's Markdown in a cell so the text beside it
shows, and replaces the pictures the widget draws there by the ones the Markdown
parser finds, `![[picture]]` included (#981), each at its address from
`resolveAssetSrc`, again on `assetsResolved`; `imageWidgets.ts` draws none for a
line of a table; #985: both read a Markdown picture through its
`readMarkdownImage`, by reference too (`referencesIn`), and `shownAsWritten` in
`focusState.ts` says where an embed or a formula is code, HTML or escaped;
`indentedCode.ts` gives code written with four spaces the class of a fenced
block; `severalCarets.ts` allows several selections, which the find bar's
Select all and `Ctrl+Shift+L` make and no other key, and types into each of them, and into a
match in a table, before the browser does, keeping each table row one row;
`commands.ts` changes every selection; #996: `tableCaret.ts` wraps the
library's `tables` and leaves out the table the caret writes by hand, which
shows as written until the caret has left it, tells that caret from one that
types in a cell (`inRow`), and says where a table is drawn in place of its text
(`isDrawnAt`), where `severalCarets.ts` types instead of the browser;
`composeAside.ts` has the browser compose a text from an input method outside
the note's own text at such a selection, or at several, and writes it to each
once it is finished; the first reads the definition CodeMirror keeps on the
library's field and the second CodeMirror's DOM observer, neither of which is
documented, so an update of either package is checked against their tests;
`scrollToHit` centres a match in a table by the row drawn for it
(`centreTableHit` in `tableSearchHits.ts`), and so does the find bar, through
the `scrollToMatch` of CodeMirror's `search`, whose matches in cells
`tableSearchHits.ts` marks while the bar is open (#981);
`renderedBlocks.tsx`, `callouts.ts` and `highlightColours.ts` read `focusState.ts`, so a blur
renders everything the way the inline preview does; #783: these layers and
`imageWidgets.ts` read the note's tree through `focusState.ts`'s
`treeSoFar`, which hands back what is parsed so far when the 50 ms parse
runs out and keeps one answer per state, so the layers share that budget,
and look again as the parser extends the tree (`refindOnParse`, `treeGrew`),
so a long note's later blocks draw without an edit; the mermaid, saved-query
and PDF widgets are the reading view's own components, drawn through
`widgetPortals.ts`'s registry and `WidgetPortals.tsx`'s portals so they keep
the page's router and saved-query contexts, and every widget is view-only;
`LiveEditor`'s `resolveNote` prop is now asynchronous, `resolveImageSrc`
is `resolveAssetSrc`, told whether the path is a wikilink's or a Markdown one
(#907), and a new `assetsResolvedFor` prop, the body the page's
asset resolution has settled for, redraws every image and PDF widget through
the resolver when it changes (`imageWidgets.ts`'s `assetsResolved` effect), so
an embed named from the Vault root resolves as it does in Reading view; the
wikilink extension skips attachment targets so an embed line is drawn by its
widget rather than styled as a missing link;
`onOpenNote` takes a `NoteLinkRef` (#851), the link's form and target, and
Markdown links to notes go through it too; `missingNoteLinks.ts` marks every
Markdown link that stays in the Vault, by whether it opens a note, for its
arrow (#852), and the
missing links the wikilink extension leaves alone, aliased wikilinks and
Markdown ones, through the `isMissingNote` prop, which reads the page's cache;
`assetsResolved` makes it look again, table cells included; a change of
`linksRevision` puts a fresh wikilink extension in place, since
the extension remembers its answers;
`noteLinks.ts`'s `createNoteLinkResolver` folds the targets the extension
asks for in one pass into one request, which `NotePage` points at the
reading view's `resolveNoteTargets`, so a link resolves by title, alias or
path as it does in Reading view and a click on `[[Note#Heading]]` opens the
note at the heading), autosave
scheduling and save state (#628: the two-second deadline survives callback
rerenders, pending text retains its base hash, `hasUnsaved()` reports pending
or refused text synchronously, text handed over while `enabled` is off stays
pending and unsaved until the page sends it (#1071), and `onSaved(result, content, sentAgainst)`
names the exact text confirmed and the hash it was written against (#695);
the note page sends by `writeApi.ts`'s `saveNoteText`, which reads the note after
a conflict and counts the save as landed when the note holds that very text, #1010; Saved is withheld while newer typing is pending, and unsaved
text holds a browser `beforeunload` warning), and attachment acceptance and insertion (#558: `attachmentRejection` takes the upload limit, `null` for unknown, and both editors call `attachmentRejectionAtCurrentLimit`, which checks the extension first and then holds the file to the limit `writeApi.ts`'s `fetchAttachmentMaxBytes` reads). `lib/writeDrafts.ts`'s `HeldDraft`/`listHeldDrafts`/
`discardHeldDraft`/`collectLegacyHeldDrafts` (#151), with `onDraftHeld` (#974) for a page that must hear of the list changing while it is open, by another tab too (#1006), are the recovery model
for drafts that predate Vault qualification, consumed by Settings'
`UnsavedDrafts.tsx`; `saveNoteDraft` also copies a displaced draft based on another hash into the
held store before replacing it (#628), refusing the new draft write if the
copy fails, and so it does with one another tab typed, on the same hash too
(#1006). A draft's `writer` (`newDraftWriter()`, one per visit of a page, with
the tab it runs in) tells them apart, and the `own` option names the copy the
caller wrote or brought back itself, whoever typed it. A moved copy with a
writer has one entry per writer, which that writer's next draft write drops,
and `dropMovedCopy` drops when its text is saved, changed back or thrown away.
A write with no `writer`, as Settings' restore is, moves any different draft.
`guardDraft` has a tab that still shows a draft keep it when another tab erased
it: in the slot when that is free and the
text was typed in this tab, else in the held-draft store under the page's own
`writer`. `clearNoteDraft` and `dropMovedCopy` first leave a `Removal` in the
key, which tells the other tabs whether the text was saved: a saved one is not
kept, nor one discarded in Settings or by clearing the browser's storage, and
`guardDraft` tells its page of each ("saved", "discarded", #1010). A page that restored a draft drops the moved copy of it once, with its own
first write.
The `onHeld` option tells the note page to show the
Settings notice after both writes succeed, without duplicating the storage
policy in the page. `isSameText` there says whether two texts are the same on
disk; `clearNoteDraft` and `dropMovedCopy` compare by it. `clearNoteDraft` takes optional `savedContent`: ordinary save
callers supply the confirmed text so another tab's or an older refused draft
is not removed; explicit discard/transfer omits it, and so does `NotePage` for
the copy its own visit wrote, once the page's newest text is saved (#990). `NotePage` surfaces a
newly held draft through the Settings notice. The live editor's external-link
opener allows only HTTP, HTTPS and mailto, including table links. The
revision refresh rechecks focus, source editing, pending edits and an edit
counter when its read returns, keeping the editor and flagging an external
change rather than replacing text typed during the request.
Every draft belongs to one person (#1062). `lib/writeDrafts.ts` puts
`person:<id>:` after `hatchdoor:` in each key it uses, for the person of
`appPerson()`, so no caller can reach another's, and no person's typing
displaces another's text. `pruneNoteDrafts` alone looks at everybody's. A key
without a person is from before that. `useWriteMode` lets nobody edit until
`appPersonKnown()` settles, so no text is typed on a page that does not know
whose it is; `claimDrafts` gives the old ones to the page's person, from `main.tsx`
after the sweep and from `App.tsx` once the person is known. Text of one
person never lands under another's sign-in, since the server compares
`X-Hatchdoor-Person` (Signing in).
Ordinary per-note and create drafts
(`saveNoteDraft`/`loadNoteDraft`/`clearNoteDraft`/`saveCreateDraft`/
`loadCreateDraft`/`clearCreateDraft`/`pruneNoteDrafts`) keep their shape, with
one change: `saveNoteDraft` returns whether the write actually landed (#330).
`NotePage`'s debounced editor draft writer — the one behind the promise the UI
makes while the user types, raises a notice on a `false`. Settings' held-draft
restore checks that result before deleting its source or navigating (#628);
reload-latest and conflict-resolution callers still discard it.
`collectLegacyHeldDrafts` reads every key before it writes any, the same
two-phase shape `pruneNoteDrafts` uses, because writing into a storage area
mid-enumeration can shift entries behind the `key(i)` cursor and skip drafts.
`api/writeApi.ts`'s `updateNote` takes an optional `{ keepalive,
expectedRelativePath }`: `keepalive` (#330) for the unload send, and
`expectedRelativePath` (#627), sent as `expected_relative_path`, the path the
page opened, which the server checks against the file the slug names now;
its `note_moved` refusal is thrown as `NoteMovedError` (`isNoteMovedError`),
never as `ConflictError`, so neither autosave nor source mode offers the other
note's text as the version on disk. `isNoteNotFoundError` (#974) reads
`note_not_found` off a refused write or a `ReadFailure`; `NotePage` consumes it. Note drafts (`lib/writeDrafts.ts`) are
keyed by Vault and Vault-relative path under `draft:note-path:`, after the
person (#627, #1062), and `NoteDraft` carries `relativePath` in place of `slug`; every
slug-keyed draft under `hatchdoor:draft:note:`, pre-#137 or Vault-qualified, is
swept into the held-draft store by `collectLegacyHeldDrafts`, and
`UnsavedDrafts.tsx` files a restored one under the path its destination read
returns; a draft the note page held by path (`holdNoteDraft`, which sets
`HeldNoteDraft.relativePath`) is looked up by that path through Note reading
and rendering's `findNoteAtPath`, never as a slug, since a root note's path
can equal a namesake's slug. For the unload send, `hooks/useNoteAutosave.ts` takes an optional `flushSave`
the `pagehide`/`visibilitychange` flush hands to `write` in place of the
ordinary sender: a fetch started while the document is being torn down is
cancelled with it. It is one send, not a side channel — the hook books its
outcome like any other save, so a tab that was only hidden comes back with a
current hash rather than conflicting on the next keystroke. That flush now
takes the pending text before the queued text, so an edit parked behind an in-flight save
leaves with the page too. The hook also takes a `noteKey` (#658): its hash, stopped
flag, queue, idle pause and status belong to that one note, a new key starts
them afresh. Leaving flushes the pending pause into that visit’s own queue,
which finishes against its own last confirmed hash (#940). A save still out
for the previous key neither holds the new
note's edits back nor drains them, while its reply reaches only the `onSaved`
captured for its own note; `NotePage`'s `onSaved` and its refusal notices act
only while the note they were sent for is open, except that a late successful
reply moves the left note's held draft onto the new hash when that draft is
the last copy the left visit wrote and is based on `sentAgainst` (#695). A
return to the same note is a new key but the same optional `noteId` (#803):
the hook keeps each note's save still out, and how a save ended after its
visit was left, by `noteId`; the return's first write waits for or reads it.
Only a visit whose text came back from the held draft (`commitRestored`, the
page's crash-recovery commit) takes that save's hash over, when it read the
version the save replaced, and does not send the same text twice; any other
text is written against the visit's own hash, so it conflicts rather than
erasing the save's edit;
`NotePage` changes the `noteId` only when **Open what is here now** opens the
address afresh. The hook tells visits apart by a token of its own, since
`NotePage`'s key restarts on a fresh mount; `NotePage` hands every mount one
`saves` record (`noteSaves`, beside the hook) and its per-address fresh-open
count, both kept at module level; tests empty the record with
`resetNoteSaves()`. On unmount the same departure flush runs,
and a return through Settings or
search carries on from how it ended, from any version that loop wrote over
(#807). `onSaved` then names the version the return held as `sentAgainst`.
`NotePage`'s `loadNote` also reads `saves` to learn what the Vault holds when
an earlier visit's save is answered after its read, or during it, when it
reads again (#1006).
`hashAfterSaves(hash)` (#990) is for a write or a comparison made beside
autosave, as Source's are: it waits for the note's save still out, queue
included, and returns the hash to go against, moved on only over a save this
visit sent or whose text it restored.
`lib/reloadGuard.ts` is the seam that keeps the
service worker from reloading over all of this: `NotePage` holds it while an
edit is unsaved, a block is open, the source editor is open (#332), or a save
is in flight, and `main.tsx`
(coordination path) asks it before pulling an update and before acting on one
that has already activated. A hold may say which edit it is for (`HeldEdit`: the
note's title, who began it and whether it saves by itself), and `heldEdit()` hands that to the
page that asks its writer to sign in again (#1035).
`hooks/useNoteActions.ts`'s Rename, Move and Archive navigate with
`NoteMovedHere` router state naming the note's old and new path (#627), which
`NotePage` reads. Its `openCreateDialog` takes an optional second
`targetVaultId` parameter (#151) so a caller outside the currently open note
— draft recovery — can pin which Vault a note is created in, overriding
`resolvePrimaryVaultId`'s inference for that one dialog session, and an
optional third `name` (#851), which a missing link fills in: the dialog then
starts from the link's values and leaves the stored draft alone until the note
is created, which clears it as every create does. `useCreateFromLink.ts` turns
a missing link into that call: it reads the link against the Vault's folders
with `newNoteFromLink`, fetching them when the Vault is outside the sidebar's
scope, and gives way to a dialog or search opened meanwhile. A create calls `forgetResolvedTargets`, since links to the new note were
remembered as missing.
`handleDeleteNote` leaves a notice with an Undo action (#848) that calls
`writeApi.ts`'s `undoDelete` and opens the restored note; a refused Undo shows
the server's sentence and keeps the button, except on `undo_unavailable`.
Both call `forgetResolvedTargets` (`note-page/wikilinks.ts`), since they change
what every link to the note resolves to, and so do the rename, move and archive
handlers, since a file that went along can keep the name a link finds it by
(#874). Undo arrives with `restored`
router state, which `NotePage` treats as a fresh visit like `created`.
`useWriteMode`'s `setWriteNotice(message, action?)` keeps a notice that still
holds an action when a later write has nothing to report (`null`), and
`dismissWriteNotice` closes any. `components/WriteNotice.tsx` draws the corner
card inside a status region that stays mounted, so a new notice is announced.

`hooks/useWriteMode.ts` fails closed in demo mode on the server's word
(#152): `GET .../write-capabilities` carries the same `demo_guard` layer every
mutation route does (`src/server.rs`'s route registration, grouped with
mutations "since it is write-capability discovery, not content browsing;
gated the same as the mutations it describes"), so the request 403s with
`demo_read_only` in demo mode and this hook's catch resolves `writeEnabled`
to `false`. It also re-derives rather than reading once per Vault (#339),
since a backend can restart into demo mode under an open tab: it takes the
collection's `demoMode` (true resolves `writeEnabled` to `false` in the same
render, no request needed) and `revision` (every collection revision re-asks
`write-capabilities`), and returns `recheck`, which `handleDemoRefusal`
calls. A first read for a Vault fails closed on any error; a re-read that
fails for any reason other than a demo refusal keeps the answer already held,
so a dropped connection mid-edit does not tear the editor down.
The notice strip calls `dismissWarnings` to clear the current warnings and
remember the identified swap warning per Vault ID in browser storage (#834).
Each response filters that warning before rendering, even on a re-read. Other
warnings remain eligible to show on the next answer. Older responses without
the warning index are shown in full. The shell hides the warnings of another
Vault while the addressed note loads, avoiding a flash of the wrong warning.
`writeApi.ts`'s `isRefusedWrite` tells a refusal (any 4xx, so nothing was written)
from a failure or no answer, by the `status` its errors carry (#1000).
`writeApi.ts` exports `isDemoReadOnlyError` (over `lib/nothingChanges.ts`), reading
the `code` every write error now carries (`parseError` returns `{message,
code}` rather than a bare string) so a demo refusal can be told apart from
every other write failure. `App.tsx`'s `handleDemoRefusal` is the
defense-in-depth backstop for a write that reaches the server anyway: one
app-authored sentence into the shared `.write-notice` strip (never the
server's own message, and never the generic inline failure state a note
action's dialog or the editor would otherwise show), plus a fresh
`loadVaults()` call and a `write-capabilities` recheck — "the app re-asks the
server what it is permitted to do" — and no retry affordance. It is threaded into `useNoteActions.ts`'s
five write handlers through one shared `handleDemoRefusal` closure local to
that hook (checked first in each catch block via `if (handleDemoRefusal(error))
return;`; closes the action dialog on a hit rather than leaving it open —
extracted rather than repeated five times once the fifth call site made the
duplication real, not premature); into `NotePage.tsx`'s `handleSave` catch
(exits editing rather than showing `ConflictError`'s or a generic error's
inline banner); into the live editor's `onUploadError` attachment-upload catch (Note
reading and rendering, above); into `NoteEditor.tsx`'s own `uploadEditorFile`
catch via a new `onDemoRefusal` prop `NotePage.tsx` passes straight through,
so a demo refusal on an in-editor attachment drop or paste clears the
editor's own inline `attachmentNotice` rather than showing it there (its
`onUploadNotice` prop hands the page the outcome of an upload that ends once the
editor is gone, #1006: an embed waits for a save still out, goes in at the caret
of the text as it is by then, and is never called inserted otherwise); and into
the live-editor autosave `save` callback `useNoteAutosave` wraps (`NotePage.tsx`
sets a local `autosaveDemoRefusal` flag on a hit, rethrows so the hook still
halts autosave for the rest of this note session the same as any other
failure, and that flag suppresses only the generic "could not reach the
vault" banner the hook's own `"error"` status would otherwise show —
`SaveState`'s terse "Not saving" pill is untouched, since it names no
message and carries no instruction either way).

**Consumed dependencies:** shared API/types/UI, router navigation, vault tree
note candidates, backend HTTP write endpoints, Application shell's
`lib/storage.ts` safe accessors (#834), Signing in's `lib/appPerson.ts`
(#1062), and (#544) Note reading and
rendering's `MermaidDiagram`, `PdfPreview`, `SavedQueryBlock`,
`resolveNoteTargets` and `cachedAssetHref`, drawn or called as they are and
never edited here; (#577) its `highlightColourMarker`, the one list of
highlight colour emoji; and (#558) the `HATCHDOOR_MAX_ATTACHMENT_BYTES`
record of Settings' `GET /api/settings` response, which
`writeApi.ts`'s `fetchAttachmentMaxBytes` reads before each pasted or dropped
file with an accepted extension, so the size check compares against the
configured limit, and treats as unknown (no size check, the server answers)
when it cannot be read within `ATTACHMENT_LIMIT_FETCH_TIMEOUT_MS`.

**Coordination paths:** `App.tsx`, `NotePage.tsx`, `types.ts`,
`note-content.css` (the `.live-editor` rules, and the `.note-body` margins
`readingLook.ts` repeats, #852), `noteEnhancements.css`, `vite.config.ts` and `src/test/setup.ts` (vitest
inlines `@atomic-editor/editor`, whose ESM imports carry no extensions, and
polyfills the `Range` rects CodeMirror measures with), `features/settings/UnsavedDrafts.tsx` (consumes the
held-draft model and `openCreateDialog`'s target-Vault override), backend
`handlers/vault_write.rs`, and `vault/write/**`.

**Invariants:** expected content hashes remain part of update concurrency;
delete stays recoverable; client validation does not replace backend path
safety; every mutation continues through backend `vault/write` (ADR-03/11).

The frontmatter builder's optional `preserveBom` argument keeps an existing
leading byte order mark through property creation, editing and removal;
`NoteEditor` and the reading view's property editor pass the original note's
marker state (#633). The frontmatter parser reads a one-line flow sequence
(`tags: [a, b]`) as a list, and the builder writes an edited list back in the
style the note used; an entry whose key, value and kind are unchanged is
written back as the note had it, quotes and blank lines included, and the
reading view's property editor saves nothing when a commit changes no text
(#817).

**nothing re-serializes a note** — the editor's document is the file's text,
the body is put back under the current frontmatter in the file's own line
ending, and no save ever rewrites what was not typed; **the floating toolbar
never mounts on a coarse pointer** (#540), where the keyboard bar carries the
formatting instead.

**Validation:** write API (`writeApi.test.ts`, including the demo_read_only
code-carrying cases), editor, action dialog, upload, draft, path,
frontmatter, conflict, and autocomplete tests; `sourceMap`,
`useNoteAutosave`, `attachmentDrop`, `live-editor/LiveEditor`,
`live-editor/commands`, `live-editor/renderedBlocks` (#544: each block kind
and callout, with the caret off and on), `live-editor/longNoteParse`
(#783: each layer draws past the first parse once parsing goes on),
`live-editor/noteLinks`, `live-editor/place` (#855),
`live-editor/readingLook`, `live-editor/tableCells`,
`live-editor/tableLinks` (#852), `live-editor/tablePictures` (#971, #981),
`live-editor/tableSearchHits` (#885), `live-editor/linkBrackets`,
`live-editor/noteWikilinks` (held to `wikilinks.cases.json`),
`live-editor/referenceLinks` and `live-editor/tableReferences` (#1004),
`live-editor/lineBlocks` and
`live-editor/severalCarets` (#985), `live-editor/tableCaret` and
`live-editor/composeAside` (#996), and
`properties` tests;
`useNoteActions.test.tsx` (#152, #848, #851), `useCreateFromLink.test.tsx`, `NotePage.missing-links.test.tsx` and `missingLinks.test.ts` (#851), `WriteNotice.test.tsx` (#848), `useWriteMode.test.ts` (#834); plus `App.write-mode.test.tsx`,
`App.demo-mode.test.tsx` (#152), and full frontend checks.

### Graph

**Kind:** product capability; suitable bounded dry-run candidate.

**Owned paths:**

- `frontend/src/components/graph/GraphPage.tsx`
- `frontend/src/components/graph/graphSimulation.ts`
- `frontend/src/styles/graph.css`

**Public contract:** `GraphPage`, graph simulation helpers (including the
island layout primitives `computeIslandCenters`, `buildIslandGraphs`, and
`createIslandSimulation` — #143; the screen-space hit test, wheel-delta
normaliser, viewport cull, budgeted label placement, island caption sizing
and count line, and island-field fit — #337; the narrow-screen column choice,
fits and island move `narrowIslandColumns`, `fitNarrowIslandField`,
`fitNarrowGraph` and `moveIslands`, #853), and the
`/api/v1/vaults/{scope}/graph` payload. Under `all` with more than one participating Vault, every Vault's
component is laid out on its own and placed as a labelled, dash-enclosed
island on one shared canvas (one zoom, one pan); at zero or one participating
component — including a single-enabled-Vault instance under `all` — the page
is byte-identical to the narrowed single-Vault graph (#118's resolution).
At the app's 920px phone breakpoint the page frames itself to the screen
(#853): upright, at most two columns of Vaults, a first view as wide as the
screen that starts at the top row when the field is too tall, labels only in
clear spots, and one Vault fitted whole; it lays out again on a resize until
the reader pans, zooms or drags. Above 920px none of this applies.
The canvas is named "Note graph" and takes focus; the arrow keys, Home and
End step the selection through the notes in title order, bringing an
off-screen note to the centre, Enter opens it and Escape clears it, with the
selection announced in a status line (#648).

**Consumed dependencies:** shared API/error/types/UI, router navigation,
`d3-force`, `useVaultDiscovery` (Vault-management order, `demoMode`, and
per-Vault condition, reused via `deriveVaultSlot(vault, count, demoMode)` for
each island's caption so a demo instance's islands clamp to the amber tier
the same as every other Vault chrome, #152), the collection client's
revision (the graph re-reads on every move and folds the answer into the live
simulation without resetting the view, #336; a re-read that fails with no graph
on screen shows its failure with Try again, and the header then shows no counts,
#845), and `describeVaultsNotDrawn` /
`joinWithAnd` from `lib/vaultParticipants.ts` (the graph's own "still being
indexed" empty-field sentence stays in `GraphPage.tsx`).

**Coordination paths:** `App.tsx`, `types.ts`, backend graph wire types/handler,
`app/vaultSlotLogic.ts`, `lib/vaultParticipants.ts`, `hooks/useVaultScope.ts`,
`test/fixtures/vaults.ts`, and responsive CSS.

**Validation:** `GraphPage.test.tsx`, `graphSimulation.test.ts`, an App route
smoke test if routing changes, and full frontend checks.

### Statistics

**Kind:** product capability.

**Owned paths:**

- `frontend/src/components/StatsPage.tsx`
- `frontend/src/styles/stats.css`

**Public contract:** `StatsPage` and the
`GET /api/v1/vaults/{vault_id}/stats/detail` payload (#137; the legacy
unscoped `/api/stats` this section previously cited was retired in #101). The
"Notes created" chart draws `activity_by_month`'s `created_count` in the order
supplied and averages over the six-month window rather than over the entries
received (#298). It shows a one-line notice when `created_date_status` is
`estimated` or `reading`, and asks again for a Vault still `reading` until it
is not (#300). Reads that failed because the server is away are one block with
Try again, however many Vaults are in scope, above the Vaults that did answer;
a Vault's own failure stays in its section, in the words of its condition, with
Try again unless the server says it cannot help, which has the server look at
that Vault's missing folder before reading again (#867). A Vault that starts or stops
answering, or publishes its first index after a read that failed (#867), is read again by itself (#845).

**Consumed dependencies:** shared API/error/types/UI, `app/vaultSlotLogic.ts`'s
`readFailureSentence`, `failedOnMissingFolder` and `vaultBehindFailure`,
`vaults/`'s `recheckVault`, and router links.

**Coordination paths:** `App.tsx`, `types.ts`, backend stats wire types/handler,
`app/vaultSlotLogic.ts`, and responsive CSS.

**Validation:** add focused component coverage for behavioral changes, affected
route tests, and full frontend checks.

### Settings

**Kind:** product capability/adapter.

**Owned paths:**

- `frontend/src/features/settings/index.ts`
- `frontend/src/features/settings/settingsApi.ts`
- `frontend/src/features/settings/layoutSettings.ts`
- `frontend/src/features/settings/layoutSettings.test.ts`
- `frontend/src/features/settings/SettingsPage.tsx`
- `frontend/src/features/settings/VaultSettingsIndex.tsx`
- `frontend/src/features/settings/VaultSettingsIndex.test.tsx`
- `frontend/src/features/settings/vaultForm.ts`
- `frontend/src/features/settings/vaultGitBehavior.ts`
- `frontend/src/features/settings/VaultCreation.tsx`
- `frontend/src/features/settings/VaultCreation.test.tsx`
- `frontend/src/features/settings/vaultCreation.ts`
- `frontend/src/features/settings/CopyLine.tsx`
- `frontend/src/features/settings/NoHomeFolders.tsx`
- `frontend/src/features/settings/FolderPicker.tsx`
- `frontend/src/features/settings/FolderPicker.test.tsx`
- `frontend/src/features/settings/UnsavedDrafts.tsx`
- `frontend/src/features/settings/UnsavedDrafts.test.tsx`
- `frontend/src/features/settings/relativeTime.ts`
- `frontend/src/features/settings/SettingsModal.tsx`
- `frontend/src/features/settings/UnsavedAreLost.tsx`
- `frontend/src/features/settings/unsavedSettings.ts`
- `frontend/src/features/settings/underIndex.ts`
- `frontend/src/features/settings/OpenLine.tsx`
- `frontend/src/features/settings/SettingsPart.tsx`
- `frontend/src/features/settings/settings.css`
- `frontend/src/features/settings/longText.test.ts`
- `frontend/src/features/settings/narrowPage.test.ts`
- `frontend/src/features/settings/SettingsPage.test.tsx`

**Public contract:** `frontend/src/features/settings/index.ts` is what other
features may import (#419): `FolderPicker`, `formatWhen`, `SettingsModal`,
`OpenLine` and `SettingsLine` (#1036), `SettingsPart` and `KeptNotice` (the frame
of a page in Settings that is no list of settings, #1037, with an `onUndo` for a change that
can be taken back, #1040, and a next step to offer as its children, #1047), `BackLink` and `Back` (the way back from a page opened from
another), `useHasUnsavedSettings` and `UnsavedAreLost` (whether a page in Settings that leaves the app
would lose changes, and the words for it, #1048), `createVault`,
`folderSource`, the CSS container `settings-main`, the width of a page in Settings, which
a feature's own stylesheet may ask (#1095; `agent-keys.css` and `public-demo.css` do), `CopyLine` (one line to copy, in a dialog or on a page), `NoHomeFolders` (what an admin does about a server with no place for home
folders, #1041), `useLayoutSettings` with its `SidebarSections` and
`NoteWidth` types, `ALL_SIDEBAR_SECTIONS` and `DEFAULT_NOTE_WIDTH`, and `settingsApi.ts`'s `patchSettings`,
`saveProved` (settings that ask for the proof, #1046) and `switchAgents`, the one definition of the `PATCH /api/settings` request that the Settings page and
the First-run checklist both send, the second for one of the two agent switches, with the
proof; the What's new pop-up sends the first for
its usage report switch (ADR-48). A save the server accepts dispatches
`SETTINGS_SAVED_EVENT` on `window`. `layoutSettings.ts`'s
`useLayoutSettings` (#684, #698) is the shell's read of the Layout section:
the two switches `HATCHDOOR_SIDEBAR_CHANGED_ON_DISK` and
`HATCHDOOR_SIDEBAR_RECENTLY_VIEWED`, and the choice `HATCHDOOR_NOTE_WIDTH`
(`default`, `wide` or `full`, anything else read as `default`). It reads
`GET /api/settings` once Settings exist, again on that event and when the tab
comes back into view, caches the answer in `hatchdoor.sidebarSections` and
`hatchdoor.noteWidth` so a reload never flashes a hidden list or a different
width, and answers both lists on and the default width in demo mode. `ExplorerPane` and `HomePage` take `sidebarSections`
as `sections` and draw nothing of a list switched off, leaving its stored fold
untouched; `NotePage` takes `noteWidth`. A `choice`-kind row draws its
options, listed in `COPY`, as a `.settings-segmented` group. The shell still imports `SettingsPage`
directly. The Settings page presents a two-level Vault-management index
from `GET /api/v1/vaults`, including disabled Vaults only in Settings, and each
selected Vault's condition, editable definition fields, identity facts, and
revisioned pause/rebuild/disconnect controls through the existing Vault API.
Security (`?page=security`, number 02, with `&open=` for a page of it, #1046) is
`features/security/`'s, and the index shows its square. The page's Usage report section
(#477) shows the `usage_report` field of the settings
response: the switch, the report text exactly as the server sent it, and,
while the report is on, the install ID and when the last report was sent
(#478).

A git-backed Vault's own page (issue #149, resolving #121) carries one
segmented Git-behaviour control offering the four behaviours legal on a
folder Hatchdoor did not clone (`local`/`existing_git`: No Git, Local
history, Pull-only, Two-way) or the two legal on one it did
(`managed_git`: Pull-only, Two-way) — illegal options are absent, not
greyed. The plaque above it states the folder's source kind as a fixed
identity fact and, once the behaviour requires a remote, gains an
affordance that opens its repository, branch and folder
(`vault_subdirectory`) lines into fields; a Vault's own `repository_path`
disk location is never itself editable here. Under Local history, where a save
ignores what is typed in the three, the ones the Vault holds are text (#880).
Every change that would alter
`same_source_identity` (`src/vault_registry.rs`) — crossing the No-Git/Git
boundary, or editing repository/branch/folder — runs one refuse-then-confirm
round trip: a confirmation modal, then a client-orchestrated
disable→PATCH(`confirm_identity_change: true`)→enable sequence. A failed
disable or a failed edit is rolled back by re-enabling and reporting nothing
changed; a failed final enable leaves the Vault paused with a persistent
red-line recovery state (a `hatchdoor:vault-recovery:{vaultId}`
`localStorage` marker, since the registry has no "wanted enabled but
couldn't" flag of its own) shown on both the Vault's own page and its
management entry in the index, each carrying one recovery button that
re-enables with a freshly fetched revision. Every step of that round trip,
the rollback and the recovery adopts the revision its response carries, so
the next Save does not conflict with the page's own change (#645). Pause,
resume and rebuild change the Vault's state only: they keep unsaved field
edits and each says what it did. The detail is keyed per Vault, and once the
collection no longer lists the open Vault it shows a disconnected state with
no Save. `vaultForm.ts` (#854) holds the page's fields as one `VaultForm` and
answers whether they differ from the Vault: `hasUnsavedChanges` compares each
field the way the registry stores it, so its rules follow the `normalize_*`
functions in `src/vault_registry.rs`. **Save Vault** is enabled only then.
`followVault` carries the form over to a newer record of the Vault, where an
edited field stays and every other one follows; a refused edit, a rolled-back
identity change included, leaves the fields as typed. The fields take no typing
while a save runs, and a save ends on a fresh collection read. Leaving the page with
unsaved fields asks through `LeaveGuard`, on a move inside Settings too, and
the save it offers is the button's own, confirmation included. The router
holds one guard at a time, so while a Vault's page is open its guard also asks
for settings left unsaved in the other sections, which `SettingsPage` hands
down as `otherUnsaved`. When a "Save and leave" is refused, there or
after the page's own confirmation, Settings opens the first section with a
refused setting, or with a changed one when the refusal names none and the page
on screen cannot show it. A section that shows the reason already stays, and so
does a Vault's page that had unsaved fields of its own, or a reader who has
opened another page meanwhile (#881). Leaving Settings while a section's own
Save runs waits for it (`runningSave`), and a refusal then opens the section the
same way; a section's rows take no typing meanwhile (#973). Sign-in is one no-sign-in/access-
token control with no separate Remove; the token field is always empty and
its state reads `saved`, `none`, or (the instant an identity field changes)
`will be cleared`. The sync schedule is a 1–1440-minute field (client-side
bounded; the registry enforces only a 60s floor) defaulting to 1440. A save
that did not edit it sends back the Vault's own `poll_interval_secs`, which the
API allows to be longer or not a whole minute (#880). One under 60s,
which the registry accepts under Local history alone, is raised to 60s when
the Vault gets a remote. The field is
shown whenever the drafted behaviour is remote-backed — this resolves #148's
outstanding AC4: the local-edit-to-commit trigger is not a configurable
debounce and does not belong to this field, which answers a different
question, how often to poll a remote for incoming changes. #267 gave that
trigger its successor without a setting: `vault_watcher.rs`'s fixed
non-configurable debounce now asks for a commit turn as well as an index
turn, so a Vault commits shortly after the writing stops. A live Git console
(shown whenever the Vault's own `git` status is not `"disabled"`) carries a
`Sync now`/`Commit now`/`Try again` button calling `POST .../sync` or
`.../retry`. Which of the first two it offers, and whether the healthy
sentence names a remote at all, comes from the Vault's `capabilities.sync`
flag rather than from its Git mode string. That flag is definition-derived,
so a failing Vault keeps its own label (#267). It
renders a failure sentence off `git_error.code` (`GIT_FAILURE_COPY`, plus an
unrecognised-code fallback). The entries marked `files` list the affected
files from `git_error.detail`'s `affected_paths` data, not from the message
string.
While a managed Vault's first clone runs, the console reads "Downloading" and not
"Healthy" (#867). While the Vault's `capabilities.publish_recovery` is true, the console also
renders `RecoveryBranchPanel` (ADR-30): the recovery branch name
(`recoveryBranchName`) with a copy control, a host link for an HTTPS remote
(`recoveryBranchUrl`), the last published commit, and
`describeRecoveryFailure`'s sentence for a refused publish, with a button
calling `POST .../recovery-branch`.
This page owns all of this wording itself; the server sends only codes
(matching this page's existing reindex/Git-init confirmation copy).
`vaultGitBehavior.ts` holds the pure Git helpers above (behaviour derivation,
identity comparison, failure-code copy, the recovery marker) split out of
the component file because a file exporting non-component values breaks
Fast Refresh (`react-refresh/only-export-components`).

Switching `mode` alone (a behaviour swap that stays within
`local`/`existing_git`'s three Git modes, or `managed_git`'s two) never needs
the Vault disabled or `confirm_identity_change`, since `mode` and
`poll_interval_secs` sit outside source identity. This page also presents
server-provided setting metadata at `/settings`, keeps copy and section
layout in the browser, confirms saves that rebuild indexing, generates an MCP
token candidate without persisting it, never shows a saved secret, PATCHes only the active
section's changed keys to `/api/settings` before replacing its state with the
complete response, and shows no instance-wide status console: #183 retired
the **Search index** and **Versioning** consoles, their two-second polling of
`/api/index-status` and `/api/git-status`, and the local-Git-initialisation
and remote-downgrade confirmations that went with them. Each Vault's own
settings page is where that information lives now.

When `GET /api/v1/vaults` reports `recovery` (the registry file itself is
unreadable, #150), `VaultSettingsIndex.tsx` replaces its whole `Vaults`
group with the same documented error block `App.tsx`'s note-pane shows,
omitting `Add a Vault`; `You` (#1034, the page `?page=you`, drawn by `features/signing-in`'s
`YourSignIn`) and `This server` are separate groups and keep working. `This server`
starts with `People and groups` (#1037, the page `?page=people`, drawn by
`features/people`), numbered 01 before the sections of settings. `?page=access` (#1040) is
the table of who can open what, drawn by `features/vault-access` without the list beside
it; `App.tsx` hands `SettingsPage` its corner card for it (`card`), and a page opened from
the table carries `from=access`. Someone who is no admin
(#1039) gets no section and no numbers, and the page opens on their first Vault. The
`Vaults` group is `Your Vaults` and `Shared with you`, with the Vaults an admin cannot read
in a fold under them (`unreadable_vaults`). While there are any, `Removed Vaults` (#1041, the
page `?page=removed`, drawn by `features/vault-access`) is the last line of an admin's group.

`VaultCreation.tsx`'s `VaultCreationDialog` (issue #153) is the one creation
flow both `Add a Vault` entry points open: the settings index's own button
here, and the zero-Vault workspace state's button in `App.tsx`, which has no
room for the flow itself and instead navigates to `/settings` carrying
`{state: {openVaultCreation: true}}`, consumed once by `SettingsPage.tsx` (via
`useLocation`, cleared with `navigate(..., {replace: true})` so a later
back/forward visit does not reopen it) and threaded down as
`VaultSettingsIndex`'s `autoOpenCreation` prop. Since #1041 the dialog asks for a name and
what the Vault starts from: an empty folder, a Git address, or, for an admin alone, a
folder on this server. The first two go into the reader's home folder, and the dialog
reads from `home_folders` of `GET /api/v1/me` whether there is a place for one. Without one
an admin gets the line to add (`NoHomeFolders`), a Git address still works for them, and
anybody else reads whom to ask. A Git address takes the address and an optional token; the
branch, the subfolder and the schedule are set on the Vault's own page afterwards. For a
folder on this server the dialog keeps `exclude_patterns` (issue #157, sent in the initial
`POST` and omitted when empty) and the Git behaviour, with `vaultGitBehavior.ts`'s
`behaviorOptions`/`buildSourceForBehavior`/`withIdentityFields`, the same composition the
edit flow uses. `vaultCreation.ts` holds the pieces specific to
creation: `folderSource`, `gitAddressSource`, `validateCreateSource`, and the
`POST /api/v1/vaults` call itself, fetching a fresh `expected_registry_revision`
immediately before submitting (the same pattern `recoverPausedVault` already
uses) rather than trusting a value read whenever the dialog opened. On success
the dialog calls back with the created `VaultSummary`: `VaultSettingsIndex`
appends it to its own list, calls the optional `onVaultCreated` prop (wired to
`App.tsx`'s `discovery.loadVaults`, so the sidebar/scope zone/explorer also
learn about the new Vault without a reload — the settings index's own list is
a separate fetch from that app-wide discovery), and opens the new Vault's own
page the same way clicking it in the index does. A registry-revision conflict
and every structured API failure render as a form-level notice without
clearing entered fields; a credential token is held only in the dialog's own
React state, never logged, never echoed back, and simply omitted from the
request body when no sign-in is chosen. A demo with nobody picked removes the button in both
entry points (`VaultSettingsIndex`'s own `demo_mode` read, and `App.tsx`
passing its `demoMode` down as `ZeroVaultState`'s `demoMode` prop) — belt and
suspenders alongside the invariant below, since the zero-Vault state renders
on a route demo visitors can otherwise reach.

`UnsavedDrafts.tsx` (#151) is a second "This server" nav entry while
`lib/writeDrafts.ts`'s `listHeldDrafts()` returns any held draft. It covers
legacy slug-keyed drafts, drafts held when a note's address changes hands
(#627) or its note is deleted (#974, heard through `onDraftHeld` when the page is
already open), older-base edits displaced by newer typing (#628), and another
tab's draft displaced by this one's or by a restore (#1006). Each row
independently offers Restore or Discard and a destination picker, pre-filled
only when exactly one Vault can accept writes. A path-held draft resolves
its exact path through `findNoteAtPath`; a legacy draft is checked by slug.
When a note exists, restore seeds its path-keyed draft slot, preserving the
held draft's own `baseContentHash`, and opens `NotePage` with `?restoreEdit=1`.
The page opens Source and removes that marker from history. If storing the
restored draft fails, including failure to preserve an existing destination
draft, the source remains held and the row reports failure without navigating
(#628). When no note exists, the row offers another Vault or restoration as
a new note through `RestoreCreateDraft`, supplied by `App.tsx`: the full held
text is written directly, and the held copy is removed only after success.
Create drafts retain their folder; held note drafts use an empty folder and
their recorded name or path. `relativeTime.ts`'s `formatWhen` accepts an ISO
string or epoch-ms number for both draft ages and Git/index status. The
section hides while empty and returns whenever another draft is held. `NotePage.tsx` separately shows a
dismissible (per view, not persisted) notice above the note body — naming
only that drafts are held and linking to this section, not repeating this
section's own explanation of what was cleared — whenever any held draft
exists; ordinary post-#137 per-note draft recovery (returning to a note and
clicking Edit) is unchanged. The one-time sweep that populates held drafts
(`collectLegacyHeldDrafts`) and the one-time removal of note- or
folder-naming browser state it cannot trust across Vault qualification
(`lib/storage.ts`'s `clearLegacyNoteScopedBrowserState` — Recent notes, the
last note opened, unfolded explorer folders, explorer scroll position; six
Vault-agnostic preferences are left untouched) both run once, synchronously,
in `main.tsx` before the app ever renders, so every component's first read
already reflects them.

`SettingsModal.tsx` (#338) is the one shell all three Settings modals render
through (Vault creation, the identity-change confirmation, the reindex
confirmation): it moves focus into the dialog on open, keeps Tab inside it,
closes on Escape (held while the dialog's own Cancel is disabled), and
returns focus to the opener. It follows `NoteActionsDialog.tsx`'s focus-in,
Tab-wrap and Escape behaviour and adds what that dialog does not: focus
return to the opener, pulling stray focus back inside, and focusing the
dialog itself when it holds no focusable control; `initialFocus` names
another control to start on (#1036). `OpenLine.tsx` holds the line that opens a
page and the row behind it (design system, section 39), first used by the
"Your sign-in" page. `settings.css` makes `.settings-page` and `.settings-main`
containers (#1095): besides a window of 900px or less, what turns a page narrow
is its own width. `underIndex.ts` says from the drawn boxes whether the
index stands on top, for the scroll to a page just opened. The modal portals its backdrop
onto `document.body` (#448), so a dialog opened from the sticky Settings
index is not trapped in that index's stacking context. While Help is open
beside it (#430, from the folder picker's link), its backdrop gives up Help's width,
Escape closes Help before the dialog, and Tab is not held inside, the What's
new dialog's rules. A Vault's own page (#338) reads the registry revision
fresh at the click for Pause, Resume and Disconnect, which carry no form
fields; a Save and the identity round trip's pause step are checked against
the revision the form was based on, and a `registry_revision_conflict`
re-reads it and asks for the Save again in plain words (an alert, never the
server's diagnostic string) rather than re-sending the stale number. A Git
behaviour switch returns whatever it takes off the screen (typed token,
sign-in choice, schedule, and for No Git the repository fields) to its saved
value, and a behaviour without a remote always sends `https_credentials`
`remove`. Each instance section's Save and Discard touch only that
section's drafts. The unsaved-drafts destination picker disables, and names
the reason for, every Vault whose `capabilities.mutate` is false or that is
paused or unavailable.

Out of this page's scope: giving a Vault a source it did not start with (its
first repository, i.e. a Local Vault becoming `managed_git`, or a bare
first-run Vault) is the separate first-run flow (#122), not a field this page
edits. `docs/design/design-system.html` is not documented against this
ticket's primitives — on this branch it predates even #120's Settings work
and has diverged from `development`'s own (also incomplete) copy; treated as
separate, pre-existing design-system documentation debt rather than in scope
here.

**Consumed dependencies:** `lib/nothingChanges.ts`, authenticated `apiFetch` and `readJson`, the settings HTTP
contract, the folder listing `GET /api/v1/folders` (for `FolderPicker.tsx`,
#430), (for `UnsavedDrafts.tsx`) `lib/writeDrafts.ts`'s held-draft
functions, `features/signing-in`'s `YourSignIn` and `features/people`'s
`PeopleAndGroups` and `usePeople` (for `SettingsPage.tsx`), `app/LeaveGuard.tsx` and `hooks/useRunningSave.ts` (for
`SettingsPage.tsx` and `VaultSettingsIndex.tsx`), and the Help reader's `useHelp` (for `SettingsModal.tsx`), `ContextualHelpLink`, `CONTEXTUAL_HELP`,
`vaultConditionHelp` and `gitConsoleHelp` (#423).

**Coordination paths:** `frontend/src/App.tsx` (route; also supplies
`vaults` and `onOpenCreateDraft` to `SettingsPage`, and seeds the standalone
create draft before opening the dialog), `frontend/src/app/ExplorerPane.tsx`
(normal-deployment navigation), `frontend/src/App.css` (stylesheet
aggregation), `frontend/src/components/NotePage.tsx` (`?restoreEdit=1`
handling and the held-drafts notice), `frontend/src/hooks/useNoteActions.ts`
(`openCreateDialog`'s target-Vault override), `frontend/src/main.tsx` (runs
the one-time legacy sweep and browser-state cleanup before rendering),
`src/server.rs` (SPA/API routes), `src/settings.rs` (settings wire
producer), and `frontend/src/types.ts`
(`VaultSource`/`VaultGitMode`, mirroring `src/vault_registry.rs`'s
same-named types, `VaultSummary`'s `source` field, now typed rather than
`unknown`, and the `FolderListing` types mirroring `src/folder_listing.rs`
for the folder picker; consumed by this section and by
`frontend/src/app/vaultSlotLogic.ts`, already listed under Vault chrome's
own `types.ts` coordination entry).

When `GET /api/settings` fails, `SettingsPage` says so once with Try again: in a
"Settings Unavailable" block on a section's page, and under the index beside a
Vault's page or the unsaved drafts. It shows none of what it would derive from
the missing answer: section counts, the footer sentence, the last agent, and a
Vault's inherited commit identity, which reads `–`. With the server away, a
Vault list that never loaded leaves the saying to that one sentence, whose Try
again reads the list too (#845).

The **Agent access (MCP)** section shows the settings response's read-only
`last_agent` (`LastAgentConnection` in `frontend/src/types.ts`) as "<name>
connected <relative time>" through `formatWhen`, or "No agent has connected
yet" (#426). The **Notes handling** section shows the response's read-only
`external_search_model` (`ExternalSearchModel` in `frontend/src/types.ts`) as one line naming the model, its
address and its note, only when one is set in `.env` (ADR-56, #829). The **Updates** section holds the
`HATCHDOOR_UPDATE_CHECK_ENABLED` switch, whose help sentence states exactly
what the daily request sends (#425); the banner itself is the Update banner's.

Add a Vault's local-folder choice (#430) defaults to `FolderPicker.tsx`, a
flat list of the Vault mount with drill-in and a breadcrumb, which reports the
picked folder's absolute path (`root` joined with its relative `path`); it
takes `value` and `onPick` only, so it renders outside the dialog too; the
First-run checklist's step 1 is its other consumer (#419), with
`vaultCreation.ts`'s `createVault` and `folderSource`.
**Type a path instead** swaps in the unchanged Folder path field; both edit
the same path draft, and the create request is the same `POST /api/v1/vaults`.
Its "My folder isn't here" and empty-mount Help links read
`CONTEXTUAL_HELP.folderOutsideMount`.
The picker's box ends in "New folder" (#494, ADR-44): a name prompt that calls
`vaultCreation.ts`'s `createFolder` (`POST /api/v1/folders`) for the folder on
screen, adds the answer to the list in the listing's order, focuses it and
reports it through `onPick` like any picked folder, so both consumers get it
with no change of their own and the Vault creation request is untouched. It
is replaced by a line naming the Vault when the folder on screen is a
registered Vault or below one, which the picker knows from the `vault` fields
of the listings it walked through; the server refuses that case regardless.
Its buttons are `type="button"` and Enter in the name is caught, because the
picker renders inside the Add a Vault form. A refusal about the folder rather
than the name links to `CONTEXTUAL_HELP.newFolderRefused`.

**Invariants:** a demo with nobody picked exposes no Settings navigation or endpoints, and one with a
demo person shows its visitors "hidden in a demo" for each field named in `hidden_in_a_demo` (#1052);
environment-managed and permanently unavailable values are records rather than
disabled form controls; secret values are never rendered from the settings
document; a held draft is deleted only through an explicit Restore or
Discard, never aged out, except that a copy moved here by another tab goes when
its own writer, or a page that had restored it by then, types on, saves it or
throws it away (#1006).

**Validation:** `SettingsPage.test.tsx`, `VaultSettingsIndex.test.tsx`,
`VaultCreation.test.tsx`, `FolderPicker.test.tsx`, `UnsavedDrafts.test.tsx`,
`longText.test.ts`, `narrowPage.test.ts`, `app/LeaveGuard.test.tsx`, affected shell tests
(`App.startup-workspace-states.test.tsx` covers the zero-Vault entry point),
frontend typecheck, then full frontend checks.

### Shared UI and styling

**Kind:** shared infrastructure.

**Owned paths:** none by default.

**Paths:**

- `frontend/src/components/Brand.tsx`
- `frontend/src/components/HiddenInDemo.tsx`
- `frontend/src/components/ui.tsx`
- `frontend/src/components/icons.tsx`
- `frontend/src/components/iconPaths.ts`
- `frontend/src/index.css`
- `frontend/src/App.css`
- `frontend/src/assets/fonts/fonts.css`
- `frontend/src/styles/base.css`
- `frontend/src/styles/topbar.css`
- `frontend/src/styles/ui-common.css`
- `frontend/src/styles/responsive.css`

**Contract and responsibility:** shared primitives, the mark with the wordmark
and the theme button of the pages outside the app's own frame (`Brand.tsx`, for
the model-setup gate and the sign-in pages), what stands in place of a value or a secret's field
on a public demo (`HiddenInDemo.tsx`, #1052), global tokens/base rules,
style aggregation, topbar/shell styles, and cross-feature responsive overrides.
The tokens in `base.css` are governed by
[`docs/design/design-system.html`](../design/design-system.html), which is
authoritative for visual decisions across every feature stylesheet; a component
the system does not yet cover gets its section added by the change that ships
it. `icons.tsx` holds the inlined Material Symbols (Sharp) set, with `iconPaths.ts` carrying the path data and a DOM builder for the live editor's floating toolbar, which CodeMirror draws outside React (#541); icons size to
`1em` and paint with `currentColor`, so callers control them through font-size
and color. Attribution lives in `THIRD_PARTY_NOTICES.md`. `assets/fonts/fonts.css`
(#475) declares the four families the `base.css` font tokens name, from `woff2`
files beside it, so the app fetches no font from another host; each family's
folder carries its licence text, and `App.css` imports the sheet first. A new
family or weight is a design-system change, not a local one. `VaultPrefix` (#140) is
the one marked-path-root primitive every flattened, scope-spanning surface
uses for Vault provenance — muted mono, a middot instead of a folder `/`,
capped at 42% of its row and eliding past that (#530), so a long Vault name
never pushes the title it prefixes off the row; the path beside it in a
search result elides at its tail, left to right (the head-first `direction:
rtl` form reordered a numbered folder's digits). `StateBlock` (`ui.tsx`) takes an optional `tone="error"` (#141) for
the documented §23 red-heading variant — a genuine failure, never the plain
empty shell — consumed wherever a partial collection read has nothing usable
and wherever an exact read fails outright. Its optional `help` node (#423)
renders on its own line under the description, for the start states' "How
does this work?" links. Its optional `details` node (#583) renders between
the two: the failed discovery's "Vaults Unavailable" block puts its
explanation there, with the `.state-block-label` and `.state-block-steps`
styles (`ui-common.css`, design system §23), since its Help page loads from the
server that is down.

`topbar.css` also carries the shell's own topbar furniture that no feature
owns (#530): the theme menu (`.theme-menu*`), the phone meta row and its
"On this page" chip and heading sheet (`.topbar-meta-row`, `.topbar-toc-*`,
`.toc-sheet-*`). They are the Application shell's, rendered by
`app/AppTopbar.tsx`, and touch no feature. The one exception is the rule that
isolates the note editor's `.live-editor` root under an open sheet, drawer,
Search, dialog or top bar menu (#888, #972), with the two beside it that order the
editor under Help and lower a table's right-click menu, which the editor
library hangs from the page's body, while any of these is open: the first two hold only while everything
else the editor floats stays inside that root.

**Coordination rule:** a feature work packet should prefer its owned stylesheet.
Changes to shared selectors, tokens, or responsive rules must name affected
features. `App.css` remains an aggregation/composition stylesheet; feature
styles should migrate only as part of a declared boundary pilot.

**Validation:** affected component/App tests, responsive manual or screenshot
review when layout changes, `python3 docs/design/palette.py` when a `base.css`
accent or token changes, and full frontend checks.

### Small shared browser utilities

**Kind:** shared infrastructure.

**Owned paths:**

- `frontend/src/lib/clipboard.ts`
- `frontend/src/lib/stateCompare.ts`
- `frontend/src/lib/vaultParticipants.ts`

**Consumers:** shell copy actions and rendered code-block controls consume
clipboard behavior. Vault Explorer consumes tree comparison, while Note reading
consumes note and link comparison. `vaultParticipants.ts` (#141) — a
`VaultReadProjection`'s `participants` down to the Vaults that did not answer
at all (`unavailable`; a `stale` participant answered from its previous
index generation and its rows are on screen, #530), and the shared "X did not
answer." sentence — is consumed by Vault
Explorer (`ChangesPanel`, and `useVaultTree` for the tree read's missing
Vaults), Search (`SearchDialog`), and the Application shell's
`app/ExplorerPane.tsx` (the tree's trailing line, the accordion's per-Vault
"did not answer" line and the empty-tree error block, #334), and Graph
(`GraphPage`: `describeVaultsNotDrawn` for Vaults that drew no island, #143,
and `joinWithAnd` for its empty-field sentence, #336). The tree is
the third surface, after the Changed on disk list and search results, whose
`partial` read names the Vaults that did not answer.

**Coordination rule:** keep these utilities behavior-only. Feature-specific
copy labels, workflows, or state ownership stay with their feature.

**Validation:** `clipboard.test.ts` and `stateCompare.test.ts`.

### Frontend test infrastructure

**Kind:** test infrastructure, not production ownership.

**Paths:**

- `frontend/src/test/setup.ts`
- `frontend/src/test/timing.ts`
- `frontend/src/test/fixtures/vaults.ts`
- all `frontend/src/**/*.test.ts`
- all `frontend/src/**/*.test.tsx`

Tests follow the production boundary they cover. Cross-feature `App.*` tests
belong to composition and must be run when their named integration changes.
`test/fixtures/vaults.ts` (#137) is the shared multi-Vault fixture set every
later slice's tests assert against: one, three, and eight Vaults, and a
builder for each non-healthy per-Vault condition (indexing, stale, sync
failed, sync stopped, conflict, unavailable) plus the collection-read
envelope/participant shapes.

Test files run with `isolate: false` (#351): each worker keeps one jsdom and
one module cache across files. `setup.ts` runs before every file and puts
back what a fresh environment would give it: it resets the module registry,
drops stylesheets earlier files injected, clears `<html>` and `<body>`
attributes, the body's children and `localStorage`, and unmounts Testing
Library renders after every test. A test that overrides anything else on
`window`, `document`, `navigator`, a prototype or a global must restore it in
its own `afterEach`. Validate a change here with
`npx vitest run --sequence.shuffle` five times in a row.

`setup.ts` gives Testing Library's `findBy...` and `waitFor` four seconds
(#1065). `vi.waitFor` does not follow that limit, so tests do not use it. An
effect can run after a `findBy...` has answered: a test waits for what the
effect does, such as moving the focus, or calls `runEffects()` from
`timing.ts` before it moves the clock. Four seconds outlast the save the app
makes by itself after two, and nearly the five before it sends a failed one
again: a test of a save at once, or of the **Try again** button itself, calls
`withoutTimer()`.

## Auxiliary repository paths

These paths are outside the runtime module catalog and require separate work
packet scope:

- `Dockerfile` and `docker-compose.yml`: packaging/deployment. The Dockerfile's
  default target produces the rootless runtime image; `verification` runs the
  default-feature locked Rust suite. BuildKit Cargo cache mounts and optional
  Cargo build controls are documented in `docs/development/container-builds.md`.
  The `runtime` stage labels the image with its repository, licence, version
  and commit, plus the MCP registry server name (#485);
  `scripts/dockerfile-labels.test.mjs` keeps the labels in step with
  `Cargo.toml`.
  Consumers are local Docker builders and external CI; no provider-specific
  configuration belongs in this contract. `docker-compose.yml` sets
  `stop_grace_period` above the Git connect plus transfer bounds in
  `git/mod.rs`, so shutdown can wait out a wedged sync turn instead of being
  killed by Docker's default 10 s grace (#322); raise it if those bounds grow.
  Validate cold/warm verification,
  source/dependency invalidation, and the final image's platform/healthcheck.
  After changing a label, run `node --test scripts/dockerfile-labels.test.mjs`.
  The image's Docker Hub page is published from
  `docs/maintenance/docker-hub/overview.md` and `short-description.txt` by
  the release hook's `images` step (#486, ADR-36 decision 7); this repository
  makes no Docker Hub call. The overview's quick start repeats the Docker
  Compose install guide, so the docs-freshness table names the overview when
  `Dockerfile`, `docker-compose.yml`, `.env.example` or that guide changes.
  After editing the overview or the short description, run `node --test scripts/docker-hub-overview.test.mjs`.
- `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`: Rust build and dependency
  coordination.
- `frontend/package.json`, lockfile, TypeScript/Vite/ESLint configuration:
  frontend build and dependency coordination.
- `assets/**`: project branding and screenshots. `assets/link-preview/link-preview.html`
  is the source of the link preview picture (ADR-47): it draws the mark and
  wordmark with the tokens in `frontend/src/styles/base.css`, and its header
  holds the command that exports `frontend/public/link-preview.png`, which
  must stay 1200 by 630 and under 300 KB. The service worker leaves that file
  out of its precache (`globIgnores` in `frontend/vite.config.ts`).
- `docs/**`: user, contributor, architecture, research, and roadmap
  documentation.
- `eval/**`: evaluation inputs and results coordinated with offline tooling.
- `.claude/cloud-prepare.sh`: dependency preparation for Claude Code cloud
  machines (#953), run by the cloud environment's setup script, which lives
  outside this repository. Its compile repeats the Cargo flags of the test line
  of `just check`; the rest of `.claude/` stays ignored. Validate with
  `shellcheck .claude/cloud-prepare.sh` and
  `node --test scripts/cloud-prepare.test.mjs`, which holds the flags equal.
- `scripts/**`: repository validation and maintenance tooling.
  `scripts/dev-person.mjs` (#1034) is who the dev helpers sign in as: it sets a
  dev instance nobody has set up as `dev-tester`, with the setup link in
  `.dev/state`, keeps the password, the key of its authenticator app
  and its last sign-in in `.dev/test-person.json` (mode 0600), works out the
  codes itself (#1035), and takes everybody off again for `just dev-people-reset`. It copies the sign-in
  routes, the cookie's name, and the people, setup-link and reset-link file names of
  `src/people/`. `scripts/dev-browser-sign-in.mjs`, started by `just
  dev-browser-sign-in`, answers the dev frontend's own pages with that person's
  cookie, on a port of its own. `scripts/proto-new.mjs` and
  `scripts/proto-serve.mjs`, started by `just proto-new` and `just proto-serve`
  (#602), capture the dev instance's screens as a static prototype and serve
  it; the capture signs in the same way and reads `THEME_KEY` in
  `frontend/src/app/constants.ts`, `SEEN_VERSION_KEY` in
  `frontend/src/features/whats-new/whatsNew.ts` and the 920px mobile layout in
  `frontend/src/App.tsx`,
  copying those names, so renaming one means editing `scripts/proto-new.mjs`
  too. It drives `playwright-core` from the frontend's dev dependencies and
  the Chrome on the path, or the one `HATCHDOOR_DEV_BROWSER` names. Validate
  with `node --test scripts/proto.test.mjs`.
  The live-acceptance helpers (#616) are `scripts/mcp-call.mjs` (`just
  mcp-call`), `scripts/dev-note.mjs` (`just dev-note`), `scripts/dev-wait.mjs`
  (`just dev-wait`, and the wait at the end of `just dev-restart-backend`)
  and `scripts/dev-browser.mjs`, the signed-in browser a Playwright script
  imports, which also holds the sign-in `proto-new` uses. They share
  `scripts/dev-common.mjs`: the dev ports, which a test holds equal to the
  `justfile`'s, the `.env` reading, and the scrubbing that keeps a sign-in
  or a token out of everything printed. Every address is built from `127.0.0.1`, so none
  can reach a deployed instance. They copy from the server the MCP handshake
  and `/mcp` path, `/health`, `/api/v1/vaults`, `/api/v1/vaults/{id}/tree`
  and `/api/v1/vaults/{id}/notes/{slug}` with its `relative_path`, the
  `/v/{vault_id}/n/{slug}` page address, and the registry's shape in
  `.dev/state/vaults.json`; from the frontend the storage keys named above.
  `dev-note` lists what it placed in `.dev/vaults/placed-notes.txt`, inside
  the tree `scripts/dev-vaults.sh` removes whole on a reset. Validate with
  `node --test scripts/dev-*.test.mjs scripts/mcp-call.test.mjs
  scripts/proto.test.mjs`;
  `dev-backend.test.mjs` runs the `justfile`'s stop and fixture recipes against
  stand-in processes.
  The dev ports, in the `justfile`, `scripts/dev-common.mjs` and `PROXY_PORT` in
  `scripts/conformance.mjs`, stay below 32768, out of Linux's source ports
  (#976); `dev-common.test.mjs` holds them there. `dev-start` gives the
  backend's to it as `PORT` and to `frontend/vite.config.ts` as
  `HATCHDOOR_DEV_BACKEND_PORT`.
  `scripts/dev-index.mjs` (#976) picks the dev backend's `HATCHDOOR_CACHE_DB`,
  one per fixture profile, and `HATCHDOOR_SETTINGS_FILE`, one for all. It copies
  the backend's default index from `src/config.rs`, keeps the settings beside the
  shared index, and counts rows of `vault_chunks` and
  `vault_embedding_progress` and reads `embedder_id` from `metadata`, as
  `src/cache/schema.rs` names them, to pick the index a new profile copies; a
  renamed table means no copy, never a failure. `scripts/dev-vaults.sh` writes the same bytes on every
  run, which is what lets a reset keep its embeddings. Validate both with
  `node --test scripts/dev-vaults.test.mjs scripts/dev-backend.test.mjs`.
  `scripts/dev-clean.mjs` (`just dev-clean`, and the size warning of
  `dev-start`) reads the layout of Cargo's build folder to remove only this
  workspace's output from one that lies outside the checkout. Validate with
  `node --test scripts/dev-clean.test.mjs`, which builds two small projects,
  after a Cargo release that changes that layout.
  `scripts/conformance.mjs`, started by `just conformance` (#617), runs the
  pinned MCP conformance suite against the dev server through a proxy that
  adds the dev helpers' agent key, restarting the backend through `just
  dev-restart-backend` with `HATCHDOOR_MCP_ENABLED` and
  `HATCHDOOR_MCP_WRITE_ENABLED` set for each posture. It reads the revisions
  from `SUPPORTED_PROTOCOL_VERSIONS` in `src/mcp/config.rs` with a pattern, so
  reshaping that constant means editing the script. It lists tools through
  `openSession` in `scripts/mcp-call.mjs` and writes under
  `docs/maintenance/conformance-evidence/`. Validate with
  `node --test scripts/conformance.test.mjs`.
  The release commands (`scripts/release-*.mjs`, ADR-36) read
  `HATCHDOOR_RELEASE_HOOK` through `devSetting` in `scripts/dev-common.mjs`,
  from the environment or the git-ignored `.release.env`. The bump rewrites
  the README's `e.g. <version>` examples, and a test in
  `scripts/release-common.test.mjs` holds them to the `Cargo.toml` version.
  Validate with `node --test scripts/release-*.test.mjs`.
  `scripts/smoke-install.sh`, started by `just smoke-install` (#569), builds
  the image from the checkout with Docker, loads it into rootless Podman and
  follows the README Quick Start there. It copies the deploy guide's API calls (`/api/model/decline-gemma`,
  `/api/settings`, `/api/v1/vaults`, `/ready`, `/api/startup-status`, MCP
  `list_vaults` and `search_notes`) and finishes the setup with the
  link in `data/state/setup-link.txt` and the one `hatchdoor --setup-link` prints,
  then gets the same person back in with the one `hatchdoor --reset-link` prints.
  The docs-freshness table pairs it
  with the README and both install guides. The release checklist
  (`CHECKLIST_ITEMS` in `scripts/release-common.mjs`) asks for a pass. It has
  no unit test; validate by running it.
  `scripts/check-mode.mjs`, run by `just check` (#710), picks the check's
  mode from the branch's changes since its merge base on `development`
  (docs-only, manual or full) and remembers the tree of the last pass in
  `.dev/check-pass.json`. It shares the base and merge-base lookup in
  `scripts/git-changes.mjs` with `scripts/check-docs-freshness.mjs`. Validate
  with `node --test scripts/check-mode.test.mjs`.
  `scripts/release-prepare.mjs` (`just release-prepare`, ADR-36 and ADR-37)
  refreshes stable Rust and the pinned Distroless runtime, audits Cargo and npm, scans both runtime platforms with Trivy before pushing, and
  imports `classify` and `branchChanges` from it to pick what a fix on the
  version-bump branch runs (#821), against the last full pass it records under
  the Git directory, and calls the `_check-scripts`, `_check-manual` and
  `check-full` recipes by name. Validate with
  `node --test scripts/release-prepare.test.mjs`.

Dependency or build configuration is never implicitly owned by the module that
wants a new dependency.

## Full validation gates

```bash
just check
```

It runs the repository's own script checks (this map's structural coverage,
the docs-freshness table, and the tests under `scripts/`), formatting, clippy
for the default and the all-features build, the backend tests with
`--features eval`, and the frontend format, lint, typecheck, test and build
steps. `CONTRIBUTING.md` lists the exact commands. Run
`npm ci` in `frontend/` first on a fresh checkout. A branch that changed only
documentation runs the script checks alone, one that also edited manual pages
adds the tests that read the manual, and a tree that already passed is not
checked again (`scripts/check-mode.mjs`, `CONTRIBUTING.md`).

`just check-full` adds the backend tests in the default configuration and with
`--all-features`, which loads real model weights. Run it for changes to
Embeddings, Reranking, model identities, or inference dependencies.

Use focused tests during development. Run the full gates before merging a
boundary or interface change.
