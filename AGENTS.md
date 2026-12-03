# AGENTS.md

Guidance for any agent (or human) working on Rustoscope. Keep this file current: when a change adds a command, a convention, or a reusable how-to, update this file in the same PR.

## What Rustoscope is

A local-first Rust tool for reviewing large, mostly AI-written GitHub pull requests as a **graph of changed code** instead of a flat diff. Given a PR it shows the functions, methods, types and fields the PR touches, the calls between them, and review signals (removed but still called, added but unused, contract changes). The reviewer approves the overall shape and opens real code only where the graph looks wrong.

- Inspired by revset.dev, but an original product: do not copy their branding, copy, or visuals.
- Local only: auth comes from an already-authenticated `gh` CLI. No OAuth, no hosted service, nothing leaves the machine. The server binds to `127.0.0.1` only.
- Speed matters: the UI must feel instant (see performance budget).

Usage (target):

```
rustoscope serve <pr number or url>   # starts a local server, opens the browser
rustoscope serve --repo <path>        # defaults to the current git repo
rustoscope serve <pr> --exclude '*_test.go'   # hide matching files (repeatable)
rustoscope serve <pr> --no-tests      # hide test files for all supported languages
rustoscope serve <pr> --editor 'zed {file}:{line}'   # or RUSTOSCOPE_EDITOR
rustoscope serve <pr> --data-dir PATH # where review marks are saved (or RUSTOSCOPE_DATA_DIR)
rustoscope load <pr>                  # print the graph as JSON instead of serving
```

## Repository layout

Planned layout (directories appear as milestones land):

```
AGENTS.md            this file (CLAUDE.md just imports it)
Cargo.toml           single crate; split into a workspace only if build time hurts
src/
  main.rs            CLI entry (clap)
  pipeline.rs        load_pr: fetch -> diff -> parse (rayon) -> classify
  process.rs         runs git/gh with readable errors
  fetch/             gh + git: PR metadata, fetching base/head, blob reads
  diff.rs            line diffs with `similar`
  filter.rs          --exclude / --no-tests globs
  lang/              LanguageSupport trait + one module per language
  extract.rs         tree-sitter declaration extraction for one file
  classify.rs        base/head matching, node states and change reasons
  model.rs           types serialised to JSON (and later to TypeScript)
  resolve.rs         heuristic, import-aware call edges
  signals.rs         review signals
  review.rs          reviewed state persisted per PR
  interdiff.rs       nodes changed since an earlier commit of the PR
  server.rs          axum JSON API + embedded frontend assets (web/dist)
  editor.rs          open a file at a line in the reviewer's editor
queries/<lang>/      tree-sitter query files (decls.scm, calls.scm, imports.scm)
tests/snapshots/     insta snapshots (whole-graph text renderings)
web/                 Svelte 5 + Vite + TS frontend; web/src/generated holds ts-rs output
docs/                README screenshots (mise run screenshots)
scripts/             dev scripts run by mise tasks (screenshots.mjs)
tests/               integration tests; tests/fixtures builds tiny git repos
```

## Commands

Tool versions (Rust, Node, pnpm, gh) are pinned in `mise.toml`. Every local command is a mise task; run `mise tasks` to list them.

```bash
mise install                 # install pinned tools (first time / after a bump)
mise run setup               # mise install + cargo fetch
mise run check               # format check, lint, tests: exactly what CI runs
mise run fmt                 # cargo fmt --all
mise run lint                # cargo clippy --all-targets -- -D warnings
mise run test                # cargo test (filter: mise run test -- <name>)
mise run snapshots           # rewrite insta snapshots, then review with git diff
mise run serve -- <pr> [--repo PATH] [--exclude GLOB] [--no-tests] [--port N] [--no-open]
mise run load -- <pr> [...]  # print the graph JSON instead of serving
mise run types               # regenerate web/src/generated from src/model.rs
mise run web                 # pnpm install + typecheck + build the UI into web/dist
mise run web-dev             # Vite dev server; proxies /api to `serve --port $RUSTOSCOPE_PORT`
mise run install             # put `rustoscope` in ~/.cargo/bin
mise run clean-refs -- PATH  # delete refs/rustoscope/* that serve created in a repo
mise run perf                # performance budget test (release build, ignored by `cargo test`)
mise run screenshots -- URL  # retake docs/*.png from a running serve (needs Google Chrome)
```

Every change must pass `mise run check` before it is pushed. CI (`.github/workflows/ci.yml`) installs the same tools with `jdx/mise-action` and runs `mise run check` on every PR. When adding a new routine command (e.g. the web build), add a mise task for it in the same PR and list it here.

## Workflow rules

1. **One PR per change.** Each milestone or fix gets its own branch off the latest `main` and its own GitHub PR, so it can be rolled back on its own (GitHub's Revert button, or `git revert -m 1 <merge sha>`). Split big milestones into several smaller PRs that each build and pass on their own.
2. **Small commits, clear messages.** Imperative subject line, body says why.
3. **PR description** covers: what works, what is stubbed, how it was verified, how to roll back.
4. **Never merge or force-push `main`.** The owner reviews and merges PRs.
5. **Ask before adding any dependency** not in the approved list below.
6. **Be honest about limits.** If call resolution is a guess, the edge is labelled `Inferred` in the data and "inferred" in the UI. PR summaries name anything stubbed.

## Approved dependencies

Rust: tokio, axum, serde, serde_json, tree-sitter, tree-sitter-go, tree-sitter-typescript, tree-sitter-javascript, tree-sitter-rust, similar, anyhow, thiserror, rayon, rust-embed, ts-rs, clap (derive), blake3, directories, open, tower-http, tracing, tracing-subscriber, mime_guess.
Rust dev-only: tempfile, insta.
Frontend: svelte 5, vite, typescript, @xyflow/svelte, elkjs, CodeMirror 6 (including @codemirror/merge and language packs), Shiki if needed for highlighting. Build glue: @sveltejs/vite-plugin-svelte (the official Svelte plugin for Vite). @lezer/highlight (CodeMirror's own highlighting package, used for `classHighlighter`).

Anything else: ask first, then add it here in the same PR.

## Coding conventions

- Errors: `thiserror` for typed errors in library modules, `anyhow` at the CLI/server edges. Add context (`.context("fetching PR head")`) where a failure would otherwise be vague.
- No `unwrap()`/`expect()` outside tests unless the invariant is local and commented.
- Shell out to `git` and `gh` through one small wrapper that captures stderr and includes the command in errors.
- API types live in `src/model.rs`, derive `Serialize` + `ts_rs::TS`, and are exported to `web/src/generated/`. Never hand-edit generated files.
- Language-specific logic stays behind the `LanguageSupport` trait; core modules must not match on a language.
- Keep the frontend bundle small; report its size in the README when it changes.

## Testing conventions

- Fixture tests build tiny git repos in a temp dir with known base/head changes (rename, signature change, removed but still called, added but unused, contract change) and assert the resulting graph.
- Tests never hit the network: tests pass a fake `gh` script via `LoadOptions::gh` (the CLI equivalent is `--gh` / `RUSTOSCOPE_GH`). Don't mutate `PATH` in tests; they run in parallel.
- Shared fixture helpers live in `tests/common/mod.rs` (`PrFixture`).
- Prefer snapshot assertions (`insta`) for whole-graph JSON, plain asserts for specific signals.

## Performance budget

- Cold start to graph visible on a 2,000-line, 30-file PR: under 2 seconds.
- Parse files in parallel (rayon); cache parse results by git blob SHA.
- Frontend: smooth 60fps pan/zoom with 500+ nodes; layout (elkjs) runs in a Web Worker; large groups collapse or virtualize.
- `mise run perf` checks the load side on a synthetic Go PR (30 files, +1,800 -1,380, 1,392 nodes, 120 unchanged caller files). `RUSTOSCOPE_PERF_KEEP=1 mise run perf` keeps the fixture and prints a `rustoscope serve` command, for checking the UI at that size.

### Measuring and keeping the budget

- **Last measured (Apple Silicon, release):** load 0.22 s. In the in-app browser, graph visible 0.7 s after navigation (ELK layout 0.43 s for ~940 boxes and ~1,300 edges). Panning: p95 frame under 10 ms. Zooming out to the whole graph: about 84 fps average, with p95 around 34 ms when hundreds of nodes mount at once.
- **Layout is the expensive part, not ELK options.** Benchmarking `elk.edgeRouting`, `thoroughness`, model order and node placement changed ELK time by under 10%. What mattered was not laying out twice: loading review marks used to rebuild the view and queue a second identical layout behind the first, so the graph showed after both (5.8 s on this fixture). `layout.ts` now reuses the last answer for an identical ELK graph and replaces the worker when a newer request supersedes a running one (ELK can't be interrupted).
- **Benchmark ELK outside the browser.** Node 24 runs `web/src/graph.ts` directly (type stripping), so a scratch `.mts` script can import `buildView` plus `elkjs/lib/elk.bundled.js` and time variants on a saved `/api/graph` JSON. Browser workers run ELK roughly 3x slower than Node, so use Node for relative comparisons only.
- **Frame timing in the in-app browser is unreliable** over longer runs: timers and `requestAnimationFrame` get throttled, so scripts stall or show multi-second frames. Measure short bursts and discard outliers.

## Non-goals (v1)

Posting comments to GitHub, AI review or summaries, multi-user, a hosted version, full semantic call resolution.

## Skills and lessons learned

Reusable how-tos and gotchas discovered while building. Append an entry whenever something took real effort to figure out, so the next change goes faster. Format: a short heading, then the steps or the gotcha.

### How to build a fixture PR repo

Use `PrFixture::new(number, base_files, |work| { /* edit the head tree */ })` from `tests/common/mod.rs`. It builds a work repo (main = base, feature = head), pushes both to a bare `origin.git` with the head as `refs/pull/N/head` (exactly how GitHub exposes PRs), and makes `clone/`, which has main but not the PR commits. Then `fixture.fake_gh(None)` gives a fake `gh` printing matching `gh pr view` JSON. Gotchas:
- Run fixture git with `GIT_CONFIG_GLOBAL=/dev/null` and a fixed identity (the `git()` helper does this) so the developer's config (signing, hooks, default branch) can't leak in.
- `git init --bare` must use `-b main`; with no global config the default is `master` and the clone checks out nothing.
- Clone with `--no-local`; a plain local clone copies the whole object store, PR commits included, which hides the fetch path.

### `gh` version differences

`mise.toml` pins a current gh, but a gh outside mise may be older. `gh` 2.30 has no `baseRefOid` field on `gh pr view`. `Gh::pr_view` retries without it when gh reports `Unknown JSON field`, then reads `base.sha` from `gh api repos/<owner>/<repo>/pulls/<n>`. Don't fall back to the base branch tip: for merged PRs it already contains the head, so the diff comes out empty. The extra call costs about 0.5 s; upgrading `gh` removes it.

### mise and Rust

mise installs Rust through rustup into the usual `~/.rustup` and `~/.cargo`, so `cargo` resolves to the rustup proxy and mise selects the pinned toolchain per directory. Bump Rust by editing `mise.toml`, not with `rustup default`. Task scripts that need arguments declare them with `usage = 'arg ...'` and read `${usage_<name>}` (see `clean-refs`). Avoid `xargs` without input guards: GNU xargs runs the command once on empty input.

### Excluding files

`src/filter.rs` has a small hand-written glob matcher (`*`, `?`, `**`, gitignore-style: no `/` means "file name anywhere"), so no glob crate was needed. Excluded files are filtered out before any blob is read and are listed in `PrSnapshot::excluded`, so the reviewer can still see what was hidden. When a language is added, add its test-file patterns to `TEST_PATTERNS`. Inline tests (Rust `#[cfg(test)]` modules) can't be excluded by path; that needs the tree-sitter stage.

### Choosing the diff base

The diff is `merge-base(base_sha, head_sha)..head_sha`, matching GitHub's "Files changed" tab. `git fetch` runs only when either SHA is missing locally, so repeat opens skip the network.

### How to add a language

1. Ask before adding its `tree-sitter-<lang>` crate (dependency rule), then `cargo add` it.
2. Write `queries/<lang>/decls.scm`, `calls.scm` and `imports.scm` using the capture conventions documented at the top of `src/lang/mod.rs` (decls: `@decl.<kind>`, `@name`, optional `@receiver`, with `impl`/`module` as transparent prefixes; calls: `@call`, `@callee`, `@receiver` or `@receiver.path`; imports: `@import.named`/`@import.namespace`, `@source`, `@name`, `@alias`).
3. Add `src/lang/<lang>.rs` implementing `LanguageSupport`.
   - Required: `id`, `extensions`, `language`, `family`, the three queries, `module_matches` (does an import string name this file?), and usually `return_type_field`.
   - Override `scope` if declarations should match across files (Go packages), `separator` for `::`-style names, `function_node` if functions hide inside wrappers (JS `const f = () => {}`), `is_test_scope` for inline test code, `self_name` for the receiver variable (`self`, `this`, Go `s`), `container_scoped` if methods must live in their type's package, and `is_entrypoint` for runtime/test-framework entry points.
4. Register it in `src/lang/mod.rs` (`static`, `all()`, `by_id`) and add a `LangId` variant.
5. Add its test-file globs to `filter::TEST_PATTERNS`.
6. Tests:
   - Unit tests in `extract.rs` listing the declarations, calls and imports of a representative file.
   - A unit test in `resolve.rs` for imports, receivers and paths.
   - A fixture test in `tests/nodes.rs` covering added/removed/modified/renamed.
   - `lang::tests::all_queries_compile` catches query typos.

### Tree-sitter gotchas

- Look up exact node and field names in the grammar's `src/node-types.json` (in `~/.cargo/registry/src/*/tree-sitter-<lang>-*/`) before writing a query; names change between grammar versions (Go's `method_spec` became `method_elem`).
- tree-sitter 0.27: `QueryCursor::matches` is a `StreamingIterator` (`while let Some(m) = matches.next()`, needs `use tree_sitter::StreamingIterator`) and captures are `m.captures()`.
- One node can match several patterns (Go `type_spec` matches the struct pattern and the catch-all type pattern); `extract` keeps the most specific kind.
- Declarations inside function bodies (closures, local helpers) are skipped on purpose; they are part of the enclosing function's body hash.
- Signatures and bodies are whitespace-normalised before comparing, so `gofmt` realignment is not a change. Container (class/struct) bodies have member declarations cut out, so a changed method doesn't also mark its class modified.

### How node matching works (`src/classify.rs`)

Base and head declarations match on (scope, qualified name, kind, ordinal). Scope is the file path, or the package directory for Go, so a Go method moved between files of a package still matches (reason `Moved`). Unmatched pairs are then paired as `Renamed` (same scope, kind, container and an identical non-trivial body, unique on both sides), then as `Moved` (same qualified name in another file). Everything left is `Added`/`Removed`. A rename that also edits the body shows as removed + added; that's a known limit.

### How call resolution works (`src/resolve.rs`)

There is no type checker, so resolution is syntactic. Per call:
- **Unqualified `f()`:** a named import, then the caller's scope.
- **The caller's own receiver** (`self`/`this`/Go `s`/`Self::`): the caller's container.
- **A namespace import** (`pkg.F`, `api.get`): that module, or external.
- **`Type::f` / `ns.f`:** the qualified-name suffix.
- **A Rust path:** module match.
- **A method on a value** (`x.Get()`): only if exactly one method in the repo has that name.

The value-method guess is `Inferred`; everything else is `Resolved`. Unresolvable calls are dropped rather than guessed.

Bare calls never guess globally. In modular code, an unimported name from another file is unreachable, so a match elsewhere is almost always a local closure or variable. An earlier version did guess, and on this repo's own PR it linked a test's `let hash = |..|` closure to `extract::hash`.

Gotchas:
- **Guesses need a complete index.** "Exactly one declaration with this name" is only fair for names the whole repo was searched for. `pipeline::search_names` lists them (changed functions, methods and classes), and `git grep -w` at the head commit finds every file mentioning one; those files become context files. Unscanned names never get guessed.
- **Callees outside changed files.** Only calls *into* changed files' declarations become edges. Calls from changed code into unchanged helpers are not shown.
- **Calls made with the old name.** Head-side calls may use a removed or renamed declaration's old name. `Fallback` lets them resolve to the old declaration, which is how `RemovedButCalled` is detected.
- **Unused check.** `AddedButUnused` uses an identifier scan (`Mentions`), not edges. A handler passed as a value or a JSX/export reference counts as used.
- **Edge ids.** Context (unchanged-file) node ids hash the path (`classify::context_node_id`), so they can't collide with changed-file node ids.

### Snapshot tests (insta)

`tests/edges.rs` renders edges and signals as sorted text and snapshots it in `tests/snapshots/`.
- After an intended change, run `mise run snapshots` and review the `.snap` diff with `git diff` before committing.
- In CI (`CI` set) insta never writes snapshots, so a missing or stale one fails the build.

### How to regenerate TypeScript types

Every type in `src/model.rs` derives `ts_rs::TS` with `#[ts(export)]`. `.cargo/config.toml` points ts-rs at `web/src/generated/` and maps `u64` to `number` (millisecond timings fit). ts-rs writes the files from generated tests, so any `cargo test` refreshes them.
- After changing a model type, run `mise run types` and commit `web/src/generated/`.
- `mise run check` (and CI) fails if those files are stale or new ones are untracked.
- Doc comments on fields become JSDoc in the generated files, so keep them accurate.

### Local server security (`src/server.rs`)

The server binds `127.0.0.1` on a random port. Each run creates a 128-bit token, which `RandomState` seeds from the OS, so no rand crate is needed. The CLI prints the token in the URL (`?token=`). The frontend sends it as `x-rustoscope-token` on every `/api` call; without it the API answers 401.
- **Host check.** A `Host` header other than `127.0.0.1:<port>` or `localhost:<port>` gets a 403, which stops DNS-rebinding pages from reaching the API even with a guessed port.
- **Static assets need no token.** They contain no PR data.
- **Missing UI.** `web/dist` is embedded with `rust-embed` (`allow_missing`), so a Rust-only build still compiles and serves a "UI not built" page.
- **Tests.** `tests/server.rs` speaks raw HTTP over `TcpStream` to avoid an HTTP-client dependency.
- **Open in editor (`POST /api/open`).**
  - Accepts only head-side paths of files in the review, and only if they canonicalize inside the checkout.
  - The editor command comes from the CLI (`--editor` / `RUSTOSCOPE_EDITOR`), never from the request.
  - The response warns when the checkout's HEAD is not the PR head.
  - A JSON POST with a custom header can't be sent cross-site without CORS, so the token check also covers CSRF.
  - `$EDITOR` is ignored: it is usually a terminal editor, which can't run from a background server.

### Frontend (`web/`)

- **Shape.** `graph.ts` turns the snapshot into a `View`: file groups, visible declarations, "+N unchanged" chips and merged edges. `layout.ts` sends it to `layout.worker.ts`, which runs ELK. `Review.svelte` maps positions to xyflow nodes. Keep `graph.ts` pure; ids must match between the view, ELK and xyflow.
- **Layout.** ELK `layered`, direction RIGHT, `hierarchyHandling: INCLUDE_CHILDREN`, so file groups are compound nodes and ELK returns child positions relative to the group, which is what xyflow's `parentId` expects. Node sizes are estimated from text length (no DOM measuring), so layout never waits for render.
- **Packing (`pack.ts`).** ELK can't separate connected components when laying out nested graphs, so every unconnected file group used to land in one column (a 30-file PR came out 1,552 x 22,115 px). The worker splits the graph into components (union-find over cross-group edges), lays each out with the same options, and skyline-packs them largest first. It tries 25 widths, from the widest part to all parts side by side, and keeps the one that fits a 1.6:1 view at the largest zoom. Result: 7,760 x 5,527 px for that PR; real PRs got shorter or stayed about the same.
- **Many ELK calls: send them together.** ELK's bundled build passes each call through a timer. Laying out 30 components one after another took 5.5 s in the in-app browser (timers throttled) against 0.4 s in Node; `Promise.all` brought it back to 0.45 s.
- **Stale layouts.** Each request gets a sequence number; replies for older requests are dropped.
- **Folding.** Unchanged declarations in changed files fold into one chip per file. Fields and properties fold into their type's box, since they are never call targets. `View.rep` maps every snapshot node id to the item that stands for it, and edges are rewritten through it.
- **Nodes are read-only.** Dragging and xyflow selection are off. Nodes and edges are `$derived` from positions plus the selection, so there's no `bind:nodes` state to keep in sync.
- **Dev loop.** Run `rustoscope serve <pr> --port 7878 --no-open`, then `mise run web-dev` and open `http://localhost:5173/?token=<token from serve>`. The Vite proxy sets `changeOrigin` so the server's Host check passes.
- **Debug vs release.** Debug builds read `web/dist` from disk, so `pnpm build` plus a reload is enough. Release builds embed it; `build.rs` reruns when `web/dist` changes.
- **Code panel.** `code.ts` holds all CodeMirror setup and is imported dynamically by `CodePanel.svelte`, so it is a separate chunk loaded on first use. Diff mode is `unifiedMergeView` (head document, base inline). Raise `diffConfig.scanLimit`: with the default (500), large files fall back to a coarse diff that marks unchanged lines as inserted.
- **Scrolling CodeMirror on open.** Pass `scrollTo` to the `EditorView` constructor. A `dispatch` right after construction (even in `requestAnimationFrame`) doesn't scroll reliably, because the editor has no size yet and frames don't run in a hidden tab.
- **Keyboard.** Shortcuts live in `Review.svelte`'s window `keydown` handler and are ignored while typing in an input or the editor. The `j`/`k` order is signals first, then changed declarations by file and line.
- **Browser checks.** The in-app browser's screenshots can lag behind the page; check state with `javascript_tool` (DOM queries, dispatching `keydown` on `document.body`) rather than trusting a screenshot.
- **Node widths.** `graph.ts::declWidth` estimates everything on a box's row (kind label, name, line counts, field count, signal badge) plus a fixed slot for the review tick, so marking a node never changes the layout. Estimating only the name made short names like `extract` render as `extr…` once the counts and badge were added.
- **README screenshots.** Taken from this repo's own PR #6 (public, has signals) with `mise run screenshots -- <url>`. `scripts/screenshots.mjs` drives headless Chrome over CDP with Node's built-in WebSocket; the in-app browser's screenshots are downscaled to the pane width, so they're too small for docs. Retake them when the UI changes visibly.
- **Type checks.** `tsc` checks `.ts` files only. `.svelte` files are compiled by Vite; there is no svelte-check (not an approved dependency).

### Review marks (`src/review.rs`)

- **Storage.** Saved per PR at `<data dir>/reviews/<owner>/<repo>/<number>.json`, by node id. The data dir defaults to the platform data folder from `directories` (`~/Library/Application Support/rustoscope` on macOS). Writes go to a temp file and are renamed into place. An unreadable file is moved to `.json.bad` rather than overwritten.
- **Staleness without history.** A mark stores a fingerprint of the change (state plus base and head signature and body hash). When a later push edits the declaration, the fingerprint differs and the mark comes back as `stale`; no old commits are needed. A rebase that changes the base side also marks it stale, on purpose: the diff the reviewer approved is different.
- **Ids.** Node ids hash scope, qualified name, kind and ordinal, so they survive pushes. A rename gives a new id and an unmarked node.
- **Old marks.** Marks for nodes that leave the graph are kept in the file, in case a later push brings the node back; `/api/review` only returns marks for nodes in the graph.
- **UI.**
  - `r` marks the selection and jumps to the next unreviewed node.
  - `j`/`k` skip reviewed nodes until every node is reviewed.
  - The rail shows progress over the same set `j`/`k` walk: signals plus changed declarations, excluding fields and context callers.
- **Tests.** Pass `ServeOptions { data_dir: Some(tempdir), .. }`. `ServeOptions::default()` keeps marks in memory.

### Interdiff (`src/interdiff.rs`, `GET /api/since?sha=`)

- **How.** Reads the PR's changed files at the earlier commit and runs `classify::build_nodes` with that commit as the base and the head as the head. Node ids follow the head side, so non-`Unchanged` results are graph node ids. No extra history model was needed.
- **Inputs.** Only hex ids are accepted (no `HEAD~1`, no branch names). A commit missing locally answers `available: false`; old heads survive in the object store until `git gc` prunes them after a force-push. Answers are cached per commit; misses are not.
- **Limits.** Files the PR doesn't change overall are not compared. A file renamed after the earlier commit is found by its base path; a declaration renamed in between shows as changed.
- **UI.** The rail's *Changes* select holds the compare commit (`null` = whole PR). It starts on the head of the newest review mark when that isn't the current head. Unchanged-since nodes get the `old` class (faded); a type counts as changed if a folded field did. `j`/`k` walk the review order narrowed to changed nodes.
- **Testing two pushes.** In a `PrFixture` head closure, commit once with `common::git(work, ...)` and record `rev-parse HEAD`, then edit again; the fixture commits the rest as the head.
