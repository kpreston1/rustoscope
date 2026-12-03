<script lang="ts">
  import { loadSource } from "./api";
  import type { ChangedFile } from "./generated/ChangedFile";
  import type { Node } from "./generated/Node";
  import type { Mode } from "./code";

  let {
    node,
    file,
    onclose,
    onopen,
  }: {
    node: Node;
    /** The changed file, or undefined for a context (unchanged) file. */
    file: ChangedFile | undefined;
    onclose: () => void;
    onopen: () => void;
  } = $props();

  // Which sides exist for this file.
  const basePath = $derived(file ? (file.status === "Added" ? null : (file.old_path ?? file.path)) : null);
  const headPath = $derived(file ? (file.status === "Removed" ? null : file.path) : node.file);
  const modes = $derived(
    (
      [
        ["diff", basePath !== null && headPath !== null],
        ["head", headPath !== null],
        ["base", basePath !== null],
      ] as [Mode, boolean][]
    )
      .filter(([, ok]) => ok)
      .map(([m]) => m),
  );

  let mode: Mode = $state("diff");
  // Default per node: removed code is only on the base side, unchanged code
  // has no diff worth showing.
  $effect.pre(() => {
    const preferred: Mode =
      node.state === "Removed" ? "base" : node.state === "Unchanged" ? "head" : "diff";
    mode = modes.includes(preferred) ? preferred : (modes[0] ?? "head");
  });

  let host: HTMLDivElement | undefined = $state();
  let status = $state("Loading…");

  // Sources are cached per path and side for the whole session.
  const cache = new Map<string, Promise<string | null>>();
  function source(path: string | null, side: "Base" | "Head") {
    if (path === null) return Promise.resolve(null);
    const key = `${side}:${path}`;
    let p = cache.get(key);
    if (!p) {
      p = loadSource(path, side).then((s) => s.text);
      cache.set(key, p);
    }
    return p;
  }

  $effect(() => {
    const el = host;
    if (!el) return;
    const opts = { mode, node, basePath, headPath };
    let view: { destroy(): void } | null = null;
    let cancelled = false;
    status = "Loading…";
    Promise.all([import("./code"), source(opts.basePath, "Base"), source(opts.headPath, "Head")])
      .then(([cm, base, head]) => {
        if (cancelled) return;
        const span = opts.mode === "base" ? opts.node.base : (opts.node.head ?? opts.node.base);
        el.replaceChildren();
        view = cm.createViewer(el, {
          mode: opts.mode,
          base,
          head,
          lang: opts.node.lang,
          focus: span ? { from: span.start_line, to: span.end_line } : null,
        });
        status = "";
      })
      .catch((err: Error) => {
        if (!cancelled) status = `Could not load source: ${err.message}`;
      });
    return () => {
      cancelled = true;
      view?.destroy();
    };
  });

  const shownPath = $derived(mode === "base" ? basePath : headPath);
</script>

<section class="code-panel" aria-label="Source code">
  <header>
    <div class="tabs" role="tablist">
      {#each modes as m (m)}
        <button role="tab" aria-selected={mode === m} class:active={mode === m} onclick={() => (mode = m)}>
          {m}
        </button>
      {/each}
    </div>
    <span class="path muted">{shownPath}</span>
    <button class="small" onclick={onopen} disabled={!node.head} title="Open in editor (e)">Open in editor</button>
    <button class="close" onclick={onclose} aria-label="Close code panel">×</button>
  </header>
  {#if status}<div class="muted code-status">{status}</div>{/if}
  <div class="cm-host" bind:this={host}></div>
</section>
