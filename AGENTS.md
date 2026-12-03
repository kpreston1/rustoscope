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
```

## Repository layout

Planned layout (directories appear as milestones land):

```
AGENTS.md            this file (CLAUDE.md just imports it)
Cargo.toml           single crate; split into a workspace only if build time hurts
src/
  main.rs, cli.rs    CLI entry (clap)
  fetch/             gh + git: PR metadata, fetching base/head, blob reads
  diff.rs            line diffs with `similar`
  lang/              LanguageSupport trait + one module per language
  extract.rs         parallel tree-sitter parsing, blob-SHA cache
  classify.rs        node states and change reasons
  resolve.rs         heuristic, import-aware call edges
  signals.rs         review signals
  review.rs          reviewed state persisted per PR
  server/            axum JSON API + embedded frontend assets
queries/<lang>/      tree-sitter query files (decls.scm, calls.scm, imports.scm)
web/                 Svelte 5 + Vite + TS frontend; web/src/generated holds ts-rs output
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
mise run serve -- <pr> [--repo PATH] [--exclude GLOB] [--no-tests]
mise run install             # put `rustoscope` in ~/.cargo/bin
mise run clean-refs -- PATH  # delete refs/rustoscope/* that serve created in a repo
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
Frontend: svelte 5, vite, typescript, @xyflow/svelte, elkjs, CodeMirror 6 (including @codemirror/merge and language packs), Shiki if needed for highlighting.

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

_(Planned entries: how to add a language, how to regenerate TypeScript types, tree-sitter query gotchas.)_
