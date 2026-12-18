# AGENTS.md

## Build Commands

```bash
# Build entire workspace
cargo build

# Build release (with LTO)
cargo build --release

# Run tests (workspace-wide)
cargo nextest run

# Run tests for a specific crate
cargo nextest run -p read-flow-core
cargo nextest run -p provider

# Run a single test
cargo nextest run -p read-flow-core test_name

# Run the BDD harness (cucumber-rs; BDD_DRIVER=rest|cosmic, default rest)
just bdd
just bdd cosmic

# Regenerate FEATURE_MATRIX.md and check feature parity
cargo nextest run -p read-flow-core feature_matrix

# Run the COSMIC desktop app
cargo run -p read-flow

# Run the standalone COSMIC EPUB reader
cargo run -p cosmic-epub-reader

# Build the showcase EPUB and open it in the standalone reader
just showcase-epub

# Run the headless server (no UI) — this is the user-facing server
cargo run -p read-flow -- --headless --address 0.0.0.0 --port 8000

# read-flow-cli (internal test harness, see Architecture below)
cargo run --bin read-flow-cli -- scan /path/to/directory

# Format code (requires nightly)
cargo +nightly fmt
```

### PWA (pwa/)

```bash
cd pwa && npm install && npm run dev
```

## Architecture

Rust workspace (edition 2024, resolver 3), multiple crates + JS PWA:

- **`read-flow-core`** (AGPL-3.0-or-later; depends on Artifex's MuPDF, AGPL-3.0-only, for PDF metadata/cover extraction) — Core lib: async SQLite (sqlx), Axum REST API (`server` feature, on by default), async file scan (tokio), tag mgmt. Also holds the internal `read-flow-cli` test-harness binary (`src/bin/read-flow-cli.rs`; subcommands `scan`, `apply-tags`, `serve`, `extract-scan-directories`, `check-missing`) — not a user-facing tool.
- **`read-flow`** (AGPL-3.0-or-later; PDF viewer derived from pop-os/cosmic-reader) — COSMIC desktop GUI **and** the headless HTTP server (`--headless`). `libcosmic` (git, pop-os). Async tokio, i18n (en/fr/nl via Fluent), observable `provider` pattern. Entry: `src/main.rs`. Package name `read-flow`, in `cosmic/` (use `cargo run -p read-flow`, not `-p cosmic`).
- **`provider`** (MIT) — DI library (edition 2021). `Provider<T>` trait with combinators (`map`, `and_then`, `cache`, etc.), `ObservableCache` with `tokio::sync::broadcast` invalidation.
- **`epub/`** (MIT) — EPUB3 container: container, package doc, nav, locator and resource resolution. No HTML parsing or layout (see `cosmic-reader-layout`, in the kit repository).
- **`cosmic-reader-layout`** and **`cosmic-reader-widgets`** (MIT) — not in this repository. They live in the kit repository `read-flow/cosmic-reader-kit` (https://github.com/read-flow/cosmic-reader-kit). Consumed as git dependencies pinned in root `Cargo.toml` `[workspace.dependencies]`. To change them: change and release them in the kit repository, then bump the pin here.
- **`cosmic-epub/`** (MIT) — EPUB chapter loading (`load_epub_chapters`, `EpubChapter`) and the EPUB reader widget. Depends on `epub/` and the kit crate `cosmic-reader-layout`.
- **`epub-reader/`** (MIT; package `cosmic-epub-reader`) — Standalone COSMIC EPUB reader, one window per book. Menus, About panel, collapsible contents sidebar (kit crate `cosmic-reader-widgets`). i18n en/fr/nl via Fluent in `epub-reader/i18n/`, language from the system locale; logs through `tracing`. Entry: `epub-reader/src/main.rs`.
- **`features/fixtures/`** (MIT; package `read-flow-fixtures`, test-only) — Shared test fixtures. `showcase/` is the unzipped source of the showcase EPUB: one book with every EPUB feature the readers support, each chapter saying what it should look like. The build script zips it to `read_flow_fixtures::SHOWCASE_EPUB` and to `target/fixtures/showcase.epub`. Tests of EPUB parsing, rendering and reading use it; when adding an EPUB feature, extend the showcase to show it (`cosmic-epub`'s `showcase_shows_every_kind_of_content` fails to compile for a new `ContentBlock` kind until then).
- **`pwa/`** — SvelteKit + TypeScript PWA. Fuse.js fuzzy search, PDF.js + epub.js rendering, IndexedDB via Dexie.

### Dependency flow
```
read-flow → read-flow-core → provider
                ↑
              pwa (independent, talks to REST API)
```

`read-flow` depends on `read-flow-core` **with** the `server` feature — the desktop app embeds the Axum server so it can run headless (`--headless`) or serve the PWA while the GUI is open. The `pwa` is independent and talks to that server over REST.

### Database

SQLite + sqlx (async). WAL mode, foreign keys on, pool ≤5. Migrations: `core/migrations/` as `{timestamp}_{description}.sql`, auto-run at startup via `sqlx::migrate!("./migrations")`.

### Configuration

Runtime config: `read-flow.toml`. Supports `$HOME`/`~`. Sections: `[database]`, `[client]`, `[server]`, `[scan]`, `[ui]`, `[online_library]` (OPDS catalogs).

Schema changes must be backwards compatible: existing databases open and work without manual migration steps or data loss.

## Workflow

- **Cargo commands**: run freely (build, test, fmt, clippy, run, etc.) without asking. Prefer token-efficient invocations (e.g. `cargo nextest run -p crate test_name` over full workspace runs when possible).
- **REQUIREMENTS.org** at workspace root: consult before implementing features, mark `DONE` when shipped. May be committed.
- **No committed design-spec docs**: brainstorming/planning-skill output (e.g. `docs/superpowers/specs/*.md`) must NOT be committed — these snapshot a design at one point in time and go stale as the code evolves. Keep the design record in the conversation only; delete any such files before committing instead of checking them in.
- **Docs reflect current state only**: committed docs (AGENTS.md, README, module docs) describe the repo as it is now, not as it was implemented. No version numbers, dates, "as of", "recently added", "new in", or migration narratives. No implementation-diary context (why a PR did X, what changed from Y) — that belongs in commit messages/PR descriptions, not docs. Write as a snapshot that stays true regardless of when it's read; update in place rather than appending history when things change. Exception: CHANGELOG.md and release notes — history is their point.
- **Config UI parity**: every setting in `read-flow.toml` MUST have a user-friendly configuration UI. When adding or changing a setting, also add/update its control in the COSMIC Preferences page (`cosmic/src/page/preferences.rs`, local config) and — for server settings exposed over the REST API (`ServerSettingsDto`) — the PWA admin settings page (`pwa/src/routes/settings/admin/+page.svelte`). Operator-local/sensitive settings (e.g. TLS cert/key, bind address/port) stay in COSMIC + the config file only, not the remote REST DTO. Add matching i18n strings (en/fr/nl).
- **Feature parity + BDD**: `FEATURES.toml` is the canonical feature catalog (id, description, expected surfaces, acknowledged gaps). New feature = add an entry there, tag every implementing surface with an `@feature: <id>` annotation (Rust doc-comment `/// @feature: x`; TS/Svelte `// @feature: x`), and add a `features/<name>.feature` scenario with steps in `cosmic/src/bdd/steps/`. `FEATURE_MATRIX.md` is generated by `core/tests/feature_matrix.rs` — never edit it by hand; regenerate with `cargo nextest run -p read-flow-core feature_matrix`. Run the BDD harness with `just bdd` (REST driver) or `just bdd cosmic`.
- **Token efficiency**: when multiple approaches exist, pick least token-expensive (targeted commands, scoped searches, narrow file reads).
- **Commit messages**: concise, no co-author line, never mention Claude or Codex.
- **Before committing**: run `cargo +nightly fmt`. Never commit unformatted code.
- **CHANGELOG.md**: user-facing change (new feature, behavior change, bug fix) = add an entry under `[Unreleased]` (`Added`/`Changed`/`Fixed`) in the same commit, so it lands in release notes.

## Code Conventions

- **Rust formatting**: nightly rustfmt, vertical imports, one per line, grouped std/external/crate (`group_imports = "StdExternalCrate"`).
- **Testing**: `rstest` (parameterized), `assert4rs`. Inline `#[cfg(test)]` modules. PWA: Vitest (`pwa/src/**/*.test.ts`).
- **COSMIC state**: observable provider/cache from `provider` crate. Settings propagate via broadcast invalidation.
- **Feature gating**: `server` feature (on `read-flow-core`) gates all Axum/REST code. The `read-flow` desktop app **does** enable it (embeds the server for `--headless` mode and PWA access).

### Style: functional

- Prefer pure functions, immutable data, transformation pipelines (`map`/`filter`/`fold` in Rust; `map`/`filter`/`reduce` in TS) over imperative loops.
  - Use of the `itertools` Rust crate is encouraged for more complicated operations.
- Functions depend only on arguments, no side effects. Isolate I/O + DB at boundary; keep logic underneath pure.
- Every non-trivial pure function gets unit test. Small, deterministic, no network/fs/DB. Use DI/params to decouple from env (see `pwa/src/lib/utils/filter.ts`, `pwa/src/lib/api/merge.ts`).

### Design: Test Driven Development (TDD)

- Write tests before or alongside implementation. Tests define the expected behaviour; code satisfies them.
- Red → Green → Refactor: start with a failing test, make it pass with minimal code, then clean up.
- New behaviour = new test first. Bug fix = failing regression test first, then the fix.
- Tests live in inline `#[cfg(test)]` modules (Rust) or `*.test.ts` files (PWA), co-located with the code they cover.
