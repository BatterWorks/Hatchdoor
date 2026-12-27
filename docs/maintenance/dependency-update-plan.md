# Dependency update plan

> Maintenance record.

Status: all seven steps complete. FastEmbed 5 is deferred because it would
impose an AVX requirement on x86_64 users.

Inventory checked on 2026-07-21. Direct dependencies are listed below; their
transitive dependencies will be refreshed through `Cargo.lock` and
`frontend/package-lock.json`, rather than manually pinned one by one.

## Target inventory

### Rust

| Package | Current resolved | Target |
| --- | ---: | ---: |
| ahash | 0.8.12 | retain |
| axum | 0.8.9 | retain |
| base64 | 0.22.1 | retain |
| blake3 | 1.8.5 | retain |
| bytemuck | 1.25.2 | retain |
| chrono | 0.4.45 | retain |
| dotenvy | 0.15.7 | retain |
| fastembed | 4.9.1 | retain (v5 deferred: requires AVX here) |
| git2 | 0.21.0 | retain |
| libc | 0.2.186 | 0.2.188 |
| notify | 8.2.0 | retain |
| rusqlite | 0.39.0 | 0.40.1 |
| serde | 1.0.229 | retain |
| serde_json | 1.0.150 | 1.0.151 |
| serde_yaml | 0.9.34+deprecated | retain — superseded by #196, replaced with serde_yaml_ng 0.10 |
| sqlite-vec | 0.1.9 | retain |
| text-splitter | 0.27.0 | 0.32.0 |
| tokenizers | 0.21.4 | 0.23.1 |
| tokio | 1.53.0 | 1.53.1 |
| tokio-stream | 0.1.18 | retain |
| tower-http | 0.6.11 | 0.7.0 |
| tracing | 0.1.44 | retain |
| tracing-subscriber | 0.3.23 | retain |
| walkdir | 2.5.0 | retain |
| zip | 2.4.2 | 8.6.0 |
| dev: tempfile | 3.27.0 | retain |
| dev: tower | 0.5.3 | retain |

### Frontend

| Package | Current declared | Target |
| --- | ---: | ---: |
| d3-force | ^3.0.0 | retain |
| mermaid | ^11.16.0 | retain |
| react, react-dom | ^19.2.7 | ^19.2.8 |
| react-markdown | ^10.1.0 | retain |
| react-router-dom | ^7.18.1 | retain |
| rehype-katex | ^7.0.1 | retain |
| remark-gfm | ^4.0.1 | retain |
| remark-math | ^6.0.0 | retain |
| vite-plugin-pwa | ^1.3.0 | retain |
| @babel/core | — | ^7.29.7 |
| @eslint/js | ^9.39.5 | ^10.0.1 |
| @resvg/resvg-js | ^2.6.2 | retain |
| @rolldown/plugin-babel | — | 0.1.8 |
| @testing-library/jest-dom | ^6.9.1 | ^7.0.0 |
| @testing-library/react | ^16.3.2 | retain |
| @types/node | ^24.13.3 | ^26.1.1 |
| @types/react | ^19.2.17 | retain |
| @types/react-dom | ^19.2.3 | retain |
| @vitejs/plugin-react | ^5.2.0 | ^6.0.3 |
| @vitest/coverage-v8 | ^4.1.10 | retain |
| eslint | ^9.39.5 | ^10.7.0 |
| eslint-plugin-react-hooks | ^7.0.1 | ^7.1.1 |
| eslint-plugin-react-refresh | ^0.4.24 | ^0.5.3 |
| globals | ^16.5.0 | ^17.7.0 |
| jsdom | ^28.1.0 | ^29.1.1 |
| png-to-ico | ^3.0.2 | retain |
| prettier | ^3.9.5 | ^3.9.6 |
| typescript | ~5.9.3 | 6.0.3 (see exception) |
| typescript-eslint | ^8.64.0 | ^8.65.0 |
| vite | ^7.3.6 | ^8.1.5 |
| vitest | ^4.1.10 | retain |

`typescript@7` is intentionally deferred: the current `typescript-eslint`
peer range ends before TypeScript 6.1, and TypeScript 7 does not yet provide
the compatible programmatic API required by that toolchain.

### Build images and tools

- `rust-toolchain.toml`: Rust 1.96.0 -> 1.97.1.
- Rust builder: `rust:1.96-slim` -> `rust:1.97-slim`.
- Frontend builder: `node:24-slim` -> `node:26-slim`.
- Pin `cargo-chef` to 0.1.77 instead of installing an unpinned latest release.
- Keep the distroless Debian 13 runtime, but refresh and pin its image digest.

## Implementation sequence

1. **Complete.** Update low-risk lockfile changes first: Cargo-compatible updates, React
   patches, Prettier, and other non-major frontend packages. Run the full Rust
   and frontend checks. Do not build Docker images.
2. **Complete.** Upgrade the frontend toolchain together: Node 26, Vite 8, plugin-react 6,
   ESLint 10, jsdom 29, and related types/lint packages. Vite 8 changes its
   bundler internals to Rolldown, so verify the custom `manualChunks` setup,
   PWA generation, development server, production build, and browser smoke
   tests.
3. **Implemented.** Upgrade `text-splitter` and `tokenizers` as one
   semantic-index change. Per request, skip the before-upgrade baseline.
   FastEmbed v5 is deferred: its ONNX Runtime 1.24 static binary introduces an
   AVX requirement on x86_64, which Hatchdoor must not impose. Token counting
   is performed through the embedder, so chunking continues to use the model's
   actual tokenizer despite the direct `tokenizers` 0.23 upgrade. Schema version
   7 and the `fastembed-v4` cache identity force one clean full reindex,
   preventing vectors from different runtimes being mixed. The full Rust suite,
   strict Clippy, and a clean BGE-small reindex plus semantic retrieval check on
   an isolated vault passed.
4. **Complete.** Upgrade `rusqlite` to 0.40.1, `tower-http` to 0.7.0, and
   `zip` to 8.6.0. The full Rust suite covers SQLite extension loading,
   FTS/vector queries, static assets, and generated ZIP downloads; all tests and
   strict Clippy passed. `rusqlite`'s virtual-table API changes do not affect
   Hatchdoor directly.
5. **Complete.** Regenerated both lockfiles and ran formatting, Rust tests,
   strict Clippy, `cargo audit`, frontend typecheck/lint/tests/build, and
   `npm audit` without building Docker images. Rust has 301 passing tests and
   no audit vulnerabilities; its audit reports two unmaintained transitive
   crates (`number_prefix` and `paste`) inherited through FastEmbed 4 and
   tokenizers. Frontend audit reports zero vulnerabilities. Prettier reports
   four pre-existing files outside this dependency update; they were left
   unchanged rather than mixing unrelated formatting into the upgrade.
6. **Complete.** Exercised the built app in an isolated temporary vault and
   cache. A fresh Nomic/FastEmbed 4 index embedded two chunks successfully;
   restart against that cache reported zero updated notes and zero newly
   embedded chunks. HTTP semantic search, SPA/PWA manifest and service worker,
   valid PNG upload, vault asset serving, and note ZIP export (including its
   referenced asset) passed. The real Jina Turbo reranker also passed an
   isolated retrieval query (Recall@5=1.0, MRR=1.0). The temporary vault,
   cache, exports, and build output were removed after validation.
7. **Complete.** Updated Rust to 1.97.1 (including the Docker builder), pinned
   `cargo-chef` to 0.1.77, and pinned the Debian 13 distroless non-root runtime
   to `sha256:d97bc0a941b8d4be647dc0ee75b264ddbb772f1ac5ba690a4309c00723b23775`.
   The application was checked with Rust 1.97.1 in an isolated Cargo target.
   No Docker image was built.

## November 2026 update (#621)

Checked on 2026-11-04 against crates.io, npm, RustSec (through OSV) and
`npm audit`. Every dependency moved to the newest version its range allowed,
and both lockfiles were regenerated; the frontend lockfile with npm 11,
because npm 10.9 crashes resolving this tree's peer set.

Moved across a major version:

- Rust: `rmcp` `=3.1.4` to `=3.8.0` (ADR-17 amended), `zip` 9, `rusqlite`
  0.41, `text-splitter` 0.33, `base64` 0.23, `getrandom` 0.4, and the
  `jsonschema` 0.60 dev-dependency.
- Frontend: Mermaid 12, `vite-plugin-pwa` 2, Vitest and
  `@vitest/coverage-v8` 5, jsdom 30, `@babel/core` 8 and
  `@rolldown/plugin-babel` 0.3. Mermaid 12 carries its own KaTeX 0.18 in the
  lazily loaded diagram chunk, which grows the precache from 3,077 KiB to
  3,331 KiB.

Held, with the reason:

- **FastEmbed 7.5.** It moves ONNX Runtime from 1.28 to 1.31 and brings no
  model, pooling or session change Hatchdoor would use. Embedding 120
  paragraphs of the manual with both versions gave Nomic v1.5 vectors that
  differ only in rounding (largest difference 2.8e-7, every top-5 neighbour
  list identical), but moved EmbeddingGemma q4 vectors measurably (lowest
  cosine 0.99955; top-5 sets differed from a fresh index in 4 of 120 queries
  when old vectors were kept). The embedder identity would have to change,
  re-embedding every deployment for no visible gain, so it waits for a
  release that brings something or a change that reindexes anyway. Moving
  to 7 also lets the `tokenizers-fe` alias go, since 7 uses tokenizers 0.23.
- **hf-hub 1.0.** A rewrite on reqwest 0.13 and hf-xet. FastEmbed still
  depends on 0.5, so moving Hatchdoor's own edge would compile both stacks.
- **TypeScript 7.** `typescript-eslint` 8.72 still supports TypeScript below
  6.1 only.
- **KaTeX 0.19.** The latest `rehype-katex` and `remark-math` require 0.16,
  so a direct 0.19 would bundle a second KaTeX with a stylesheet that does
  not match the one rendering notes.

Still reported after the update: `unsafe-libyaml` (through `serde_yaml_ng`)
and `paste` are unmaintained with no fix; KaTeX 0.16's low-severity advisory
(fixed from 0.18.2); and `minimatch`, `glob` and `deepmerge` advisories under
ESLint and Workbox, which pin the affected major versions. All three of the
last are build and lint time only.

## December 2026 update (#837)

Checked on 2026-12-23 with `cargo audit`, which reported no vulnerability and
eight warnings.

Four were versions withdrawn from crates.io: `serde`, `serde_core` and
`serde_derive` 1.0.229 and `pin-project-lite` 0.2.17. They moved to 1.0.230
and 0.2.19, in the lockfile only.

**Held: git2 0.22.** It fixes RUSTSEC-2026-0706, unsound code in
`DiffBinaryFile::data()`, which Hatchdoor never calls, so `cargo audit` keeps
naming `git2` 0.21 without Hatchdoor being exposed. The update also moves the
vendored libgit2 from 1.9 to 2.0.0, released on 2026-12-19, and that changes
Git sync. A backend built with each version ran the same script against a
throwaway HTTPS remote. Clone, commit and push, pull, merge, conflict,
recovery branch, refused push, refused sign-in, missing branch and Local
history ended the same. These did not:

- A remote that offers TLS 1.2 with older cipher suites only
  (`ECDHE-RSA-AES256-SHA384` was tried) syncs with 0.21 and fails with
  `managed_git_remote_unreachable` with 0.22.
- Reading a Vault's status rewrites `.git/index`, where 0.21 leaves it alone.
  `StatusOptions::update_index(false)` turns that off.
- Repositories in Git's SHA-256 and reftable formats, which 0.21 refuses, open
  and sync. `shallow_grafts` in `src/git/note_history.rs` would then need to
  read SHA-256 commit IDs, or a shallow clone dates its notes wrongly.

The maintainer decided on 2026-12-25 to stay on 0.21 for now (#865): older
remotes keep syncing, and there is time for the first bugs in libgit2 2.0 to be
found and fixed. #1012 asks the question again on 2027-02-01. Ask it sooner if
Hatchdoor is exposed to a flaw that no `git2` 0.21 or `libgit2-sys` 0.18 release
fixes, or when libgit2 2.1 comes out: libgit2 gives security fixes to its latest
two minor versions only, so 1.9 stops getting them then.

Until then, take each 1.9 security fix as a lockfile update of `libgit2-sys`
0.18. `cargo audit` can miss these, as it did not name 1.9.8, so check the
libgit2 and `libgit2-sys` releases by hand.

**libgit2 1.9.8 (#863).** A security release, published on 2026-12-15. It came
in through `libgit2-sys` 0.18.9, in the lockfile only. In every
case tried with ordinary files, a backend built with 1.9.7 and one built with
1.9.8 ended the same way: clone, commit and push, pull, merge, conflict, recovery
branch, refused push, refused sign-in, missing branch and Local history.

One fix changes what Hatchdoor can sync. To stop a remote from exhausting
memory, 1.9.8 refuses any object of 2 GiB or more, both in a download and when
reading it back out of a local pack. With 1.9.7 such a file synced. Left alone,
1.9.8 made a clone fail as a passing network error and start again every
minute, and a rename on the remote removed the file from the checkout before
failing to write it back. Hatchdoor now checks sizes before a sync writes to the
checkout and reports `managed_git_file_too_large` (`src/git/mod.rs`,
`MAX_OBJECT_BYTES`). A Two-way Vault also leaves a changed file over that size
out of its commits, so that it never pushes one it could not download again
(#890). The library's limit stays at its default. A libgit2 update
that moves the limit or rewords its errors has to move that constant and
`object_too_large` with it.

Three more warnings stay. Each says that a package is no longer maintained,
none names a flaw, and no maintained release exists to move to:

| Package | Advisory | Brought in by | What would let it go |
| --- | --- | --- | --- |
| chrono 0.4.45 | RUSTSEC-2026-0543 | Hatchdoor itself, `rmcp` and `schemars` | Moving Hatchdoor's dates to `jiff` or `time`, and `rmcp` and `schemars` dropping it too |
| paste 1.0.15 | RUSTSEC-2024-0436 | `tokenizers` 0.22 and 0.23, `pulp` and `rav1e` under the `image` package FastEmbed uses, and, in the `eval` build only, the `gemm` packages under `candle-core` | All of those replacing it upstream |
| unsafe-libyaml 0.2.11 | RUSTSEC-2024-0449 | `serde_yaml_ng` 0.10.0, its newest release, which reads and writes note properties | Another YAML package, or a `serde_yaml_ng` release built on a different parser |

Replacing `chrono` or `serde_yaml_ng` is a change of its own: the YAML package
decides how note properties are read and written. No ignore list hides these
warnings, so `cargo audit` keeps printing them.

## Upstream references

- [Vite 8 migration guide](https://vite.dev/guide/migration.html)
- [ESLint 10 migration guide](https://eslint.org/docs/latest/use/migrate-to-10.0.0)
- [TypeScript 7 announcement](https://devblogs.microsoft.com/typescript/announcing-typescript-7-0/)
- [fastembed v5 release](https://github.com/Anush008/fastembed-rs/releases/tag/v5.0.0)
- [text-splitter documentation](https://docs.rs/crate/text-splitter/latest)
- [rusqlite releases](https://github.com/rusqlite/rusqlite/releases)
- [zip changelog](https://github.com/zip-rs/zip2/blob/main/CHANGELOG.md)
- [git2 changelog](https://github.com/rust-lang/git2-rs/blob/master/CHANGELOG.md)
- [libgit2 1.9.8 release](https://github.com/libgit2/libgit2/releases/tag/v1.9.8)
- [libgit2 2.0.0 release](https://github.com/libgit2/libgit2/releases/tag/v2.0.0)
