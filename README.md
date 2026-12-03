# rustoscope

Review a large GitHub pull request as a graph of the code it changes: the functions, methods and types it touches, the calls between them, and signals such as "removed but still called" or "signature changed, callers not updated". Everything runs locally through your authenticated `gh` CLI.

```bash
mise install && mise run install   # builds the UI and installs `rustoscope`
rustoscope serve 123               # PR number or URL; opens the browser
```

See [AGENTS.md](AGENTS.md) for development commands and how the pieces fit.

## Frontend bundle size

Measured with `mise run web` (Vite production build):

| asset | raw | gzip |
|---|---|---|
| app JS (Svelte, xyflow) | 259 kB | 87 kB |
| CSS | 25 kB | 5 kB |
| layout worker (ELK) | 1.47 MB | 448 kB |

The ELK worker loads in parallel with the graph JSON and keeps layout off the main thread.
