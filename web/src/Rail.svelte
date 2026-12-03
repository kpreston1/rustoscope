<script lang="ts">
  import type { SvelteSet } from "svelte/reactivity";
  import type { PrSnapshot } from "./generated/PrSnapshot";
  import { SEVERITY_ORDER, STATES, type Filters } from "./graph";
  import Search from "./Search.svelte";

  let {
    snapshot,
    filters = $bindable(),
    expanded,
    layoutMs,
    progress,
    done,
    savedTo,
    onselect,
  }: {
    snapshot: PrSnapshot;
    filters: Filters;
    expanded: SvelteSet<string>;
    layoutMs: number;
    progress: { total: number; done: number; stale: number };
    done: Set<string>;
    savedTo: string | null;
    onselect: (id: string) => void;
  } = $props();

  const pr = $derived(snapshot.pr);
  const counts = $derived.by(() => {
    const c = { Added: 0, Removed: 0, Modified: 0, Unchanged: 0, context: 0 };
    for (const n of snapshot.nodes) {
      if (n.context) c.context++;
      else c[n.state]++;
    }
    return c;
  });
  const inferred = $derived(snapshot.edges.filter((e) => e.confidence === "Inferred").length);
  const names = $derived(new Map(snapshot.nodes.map((n) => [n.id, n.qualified_name])));
  const changedFiles = $derived(new Set(snapshot.nodes.filter((n) => !n.context).map((n) => n.file)));

  const KIND_LABEL = {
    RemovedButCalled: "removed but called",
    ContractChange: "contract change",
    AddedButUnused: "added but unused",
  };

  function expandAll() {
    for (const f of changedFiles) expanded.add(f);
  }
</script>

<aside class="rail">
  <header>
    <div class="pr-num">
      <a href={pr.url} target="_blank" rel="noreferrer">#{pr.number}</a>
      <span class="muted">by {pr.author}</span>
    </div>
    <h1>{pr.title}</h1>
    <div class="refs muted"><code>{pr.base_ref}</code> ← <code>{pr.head_ref}</code></div>
  </header>

  <Search nodes={snapshot.nodes} {onselect} />

  <section class="progress" title={savedTo ? `Saved to ${savedTo}` : "Not saved: marks last until the server stops"}>
    <div class="progress-line">
      <span>Reviewed <strong>{progress.done}</strong> of {progress.total}</span>
      {#if progress.stale}<span class="stale-count">{progress.stale} changed since</span>{/if}
    </div>
    <div class="bar"><div class="fill" style="width: {progress.total ? (100 * progress.done) / progress.total : 0}%"></div></div>
    <label class="filter">
      <input type="checkbox" bind:checked={filters.reviewed} />
      show reviewed
    </label>
  </section>

  <section>
    <h2>Show</h2>
    {#each STATES as state (state)}
      <label class="filter">
        <input type="checkbox" bind:checked={filters[state]} />
        <span class="swatch state-{state}"></span>
        {state.toLowerCase()}
        <span class="count">{counts[state]}</span>
      </label>
    {/each}
    <label class="filter">
      <input type="checkbox" bind:checked={filters.context} />
      <span class="swatch context"></span>
      callers in unchanged files
      <span class="count">{counts.context}</span>
    </label>
    {#if counts.Unchanged > 0}
      <button class="link" onclick={expandAll}>Expand unchanged in every file</button>
      {#if expanded.size > 0}
        <button class="link" onclick={() => expanded.clear()}>Collapse all</button>
      {/if}
    {/if}
  </section>

  <section class="signals">
    <h2>Signals <span class="count">{snapshot.signals.length}</span></h2>
    {#if snapshot.signals.length === 0}
      <p class="muted">Nothing flagged.</p>
    {/if}
    {#each SEVERITY_ORDER as sev (sev)}
      {#each snapshot.signals.filter((s) => s.severity === sev) as s, i (s.node + s.kind + i)}
        <button class="signal sev-{sev}" onclick={() => onselect(s.node)}>
          <span class="sig-head">
            <span class="sev">{sev}</span>
            <span class="sig-kind">{KIND_LABEL[s.kind]}</span>
          </span>
          <span class="sig-name">{names.get(s.node)}{#if done.has(s.node)} <span class="review-mark">✓</span>{/if}</span>
          <span class="sig-msg">{s.message}</span>
        </button>
      {/each}
    {/each}
  </section>

  <footer class="muted">
    {snapshot.files.length} files · {snapshot.nodes.length} declarations · {snapshot.edges.length} calls
    {#if inferred}({inferred} inferred){/if}
    <br />
    loaded in {snapshot.stats.total_ms} ms
    {#if layoutMs}· layout {layoutMs} ms{/if}
    {#if snapshot.excluded.length}
      <br />{snapshot.excluded.length} files hidden by {snapshot.exclude_patterns.join(", ")}
    {/if}
  </footer>
</aside>
