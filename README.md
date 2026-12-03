# rustoscope

Review a large GitHub pull request as a graph of the code it changes: the functions, methods and types it touches, the calls between them, and signals such as "removed but still called" or "signature changed, callers not updated". Everything runs locally through your authenticated `gh` CLI.

```bash
mise install && mise run install   # builds the UI and installs `rustoscope`
rustoscope serve 123               # PR number or URL; opens the browser
```

See [AGENTS.md](AGENTS.md) for development commands and how the pieces fit.

## Reviewing

- `j` / `k` step through the changed declarations, flagged ones first. `/` searches, `Enter` shows the code (diff, head or base), `e` opens it in your editor, `Esc` backs out, and `?` lists the keys.
- **Editor.** Set `RUSTOSCOPE_EDITOR` (or `serve --editor`) to a command with `{file}` and `{line}`, e.g. `zed {file}:{line}` or `idea --line {line} {file}`. Without it, `code -g` is used if VS Code is installed, otherwise the OS opens the file. The file opened is the one in your checkout, so check out the PR branch for the lines to match; the UI warns when they don't.

## Frontend bundle size

Measured with `mise run web` (Vite production build):

| asset | raw | gzip |
|---|---|---|
| app JS (Svelte, xyflow) | 270 kB | 90 kB |
| CSS | 30 kB | 6 kB |
| layout worker (ELK) | 1.47 MB | 448 kB |
| code panel (CodeMirror), loaded on first use | 513 kB | 177 kB |

The ELK worker loads in parallel with the graph JSON and keeps layout off the main thread. CodeMirror is only fetched when the code panel first opens.
