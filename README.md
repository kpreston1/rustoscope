# rustoscope

Review a large GitHub pull request as a graph of the code it changes: the functions, methods and types it touches, the calls between them, and signals such as "removed but still called" or "signature changed, callers not updated". Everything runs locally through your authenticated `gh` CLI.

```bash
mise install && mise run install   # builds the UI and installs `rustoscope`
rustoscope serve 123               # PR number or URL; opens the browser
```

See [AGENTS.md](AGENTS.md) for development commands and how the pieces fit.

## Reviewing

- `j` / `k` step through the changed declarations you haven't reviewed yet, flagged ones first. `r` marks one reviewed and moves on. `/` searches, `Enter` shows the code (diff, head or base), `e` opens it in your editor, `Esc` backs out, and `?` lists the keys.
- **Review marks** are saved per PR (in your platform data folder, or `--data-dir`), so you can stop and come back. When a later push changes a declaration you already reviewed, it shows as "changed since" and goes back on your list.
- **What's new since a push.** The rail's *Changes* menu compares the head with an earlier commit of the PR: your last review, or any PR commit. Declarations whose code hasn't changed since then fade, the rail shows how many did change, and `j` / `k` walk only those. When you reopen a PR after new pushes, it starts on "since your last review". Old heads that were force-pushed away and garbage-collected can't be compared.
- **Editor.** Set `RUSTOSCOPE_EDITOR` (or `serve --editor`) to a command with `{file}` and `{line}`, e.g. `zed {file}:{line}` or `idea --line {line} {file}`. Without it, `code -g` is used if VS Code is installed, otherwise the OS opens the file. The file opened is the one in your checkout, so check out the PR branch for the lines to match; the UI warns when they don't.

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
