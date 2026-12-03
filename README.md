# rustoscope

Review a large GitHub pull request as a graph of the code it changes: the functions, methods and types it touches, the calls between them, and signals such as "removed but still called" or "signature changed, callers not updated". You approve the overall shape and open real code only where the graph looks wrong.

Everything runs on your machine. Rustoscope uses your authenticated `gh` CLI and local `git`, serves the UI on `127.0.0.1` only, and sends nothing anywhere else.

![A PR as a graph: the selected function's callers are highlighted, and the rail lists its contract-change signal](docs/graph.png)

## Install

Needs `git`, an authenticated [`gh`](https://cli.github.com/), and [mise](https://mise.jdx.dev/), which installs the pinned Rust, Node and pnpm.

```bash
mise install && mise run install   # builds the UI and installs `rustoscope` into ~/.cargo/bin
```

## Use

Run it inside a clone of the repository the PR belongs to:

```bash
rustoscope serve 123                       # PR number or URL; opens the browser
rustoscope serve 123 --no-tests            # hide test files and Rust #[cfg(test)] modules
rustoscope serve 123 --exclude 'gen/**'    # hide matching files (repeatable)
rustoscope load 123 > graph.json           # print the graph as JSON instead
```

Other options: `--repo PATH` (default: the current directory), `--remote NAME` (default `origin`), `--port N`, `--no-open`, `--editor CMD`, `--data-dir PATH`. Run `rustoscope serve --help` for details.

Rustoscope fetches the PR's head into `refs/rustoscope/pr/<n>/*`; it never touches your branches or working tree. `mise run clean-refs -- PATH` removes those refs.

## What the graph shows

- **Boxes** are declarations in the changed files: functions, methods, types (with their fields folded in), and callers found in unchanged files (dashed). The left edge colour gives the state: added, removed, modified or unchanged. Unchanged declarations of a changed file fold into a "+N unchanged" chip; click it to expand.
- **Arrows** are calls. A dashed arrow is *inferred*: the call is on a value whose type isn't known, and exactly one method in the repository has that name.
- **Signals**, most severe first:

| signal | severity | meaning |
|---|---|---|
| removed but called | high | a removed (or renamed) declaration is still called from head code |
| contract change | high | a signature or return type changed and some call sites were not touched by the PR |
| contract change | medium | as above, but every call site was updated in the PR, so it's worth a look rather than a likely bug |
| added but unused | medium (low for methods) | new code that nothing calls or mentions |

## Reviewing

- `j` / `k` step through the changed declarations you haven't reviewed yet, flagged ones first. `r` marks one reviewed and moves on. `/` searches, `Enter` shows the code (diff, head or base), `e` opens it in your editor, `Esc` backs out, and `?` lists the keys.
- **Review marks** are saved per PR (in your platform data folder, or `--data-dir`), so you can stop and come back. When a later push changes a declaration you already reviewed, it shows as "changed since" and goes back on your list.
- **What's new since a push.** The rail's *Changes* menu compares the head with an earlier commit of the PR: your last review, or any PR commit. Declarations whose code hasn't changed since then fade, the rail shows how many did change, and `j` / `k` walk only those. When you reopen a PR after new pushes, it starts on "since your last review". Old heads that were force-pushed away and garbage-collected can't be compared.
- **Editor.** Set `RUSTOSCOPE_EDITOR` (or `serve --editor`) to a command with `{file}` and `{line}`, e.g. `zed {file}:{line}` or `idea --line {line} {file}`. Without it, `code -g` is used if VS Code is installed, otherwise the OS opens the file. The file opened is the one in your checkout, so check out the PR branch for the lines to match; the UI warns when they don't.

![The code panel: an inline diff of the selected function, with its signature change and callers in the details panel](docs/code.png)

## Limits

Rustoscope reads syntax, not types. What it gets wrong, roughly in order of how often you'll notice:

- **Call resolution is a heuristic.** Calls are linked through imports, the caller's own receiver (`self`, `this`, a Go receiver), qualified paths, and same-scope names. Method calls on a value of unknown type are linked only when exactly one method in the repo has that name (labelled inferred). Interface and trait dispatch, function values, callbacks, generics, re-exports through barrel files, and dynamic JS calls are missed; such calls are dropped rather than guessed.
- **Only calls into changed files are drawn.** Changed code calling unchanged helpers isn't shown. Callers in unchanged files are found by a whole-word `git grep` for the changed names, so they're complete for those names but very common names can pull in noise.
- **Languages:** Go, TypeScript, TSX, JavaScript and Rust. Other files appear in the file list with line counts only. Declarations inside function bodies (closures, local helpers) are part of their enclosing function.
- **Renames:** a declaration renamed *and* edited in the same PR shows as removed plus added. A rename with an identical body is detected.
- **"Added but unused"** uses an identifier scan, so a name that appears anywhere (a string, a comment, a different variable) counts as used.
- **Interdiff:** compares only files the PR changes overall; old heads that were force-pushed away and garbage-collected can't be compared.
- **Big graphs:** unconnected parts are packed side by side to fit the screen, but within one connected part ELK's layered layout can still run long. Zooming out to the whole graph can drop frames.
- **Open in editor** opens your checkout's copy of the file, so line numbers match only when the PR branch is checked out (the UI warns).

## Performance

On a synthetic 30-file Go PR (+1,800 −1,380 lines, about 1,400 declarations and 1,500 calls), a cold `rustoscope serve` loads in about 0.2 s (release build, Apple Silicon), and the graph is on screen about 0.7 s after the page opens. Panning stays smooth; zooming out to the whole graph can drop frames while hundreds of boxes appear at once. Reproduce with `mise run perf`.

## Frontend bundle size

Measured with `mise run web` (Vite production build):

| asset | raw | gzip |
|---|---|---|
| app JS (Svelte, xyflow) | 277 kB | 94 kB |
| CSS | 31 kB | 6 kB |
| layout worker (ELK) | 1.47 MB | 448 kB |
| code panel (CodeMirror), loaded on first use | 513 kB | 181 kB |

The ELK worker loads in parallel with the graph JSON and keeps layout off the main thread. CodeMirror is only fetched when the code panel first opens.
