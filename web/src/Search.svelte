<script lang="ts">
  import type { Node } from "./generated/Node";

  let { nodes, onselect }: { nodes: Node[]; onselect: (id: string) => void } = $props();

  let query = $state("");
  let active = $state(0);
  let input: HTMLInputElement | undefined = $state();

  /** Lower is better: name prefix, then name substring, then path/qualified match. */
  function rank(n: Node, q: string): number {
    const name = n.name.toLowerCase();
    const qualified = n.qualified_name.toLowerCase();
    let score: number;
    if (name === q) score = 0;
    else if (name.startsWith(q)) score = 1;
    else if (name.includes(q)) score = 2;
    else if (qualified.includes(q)) score = 3;
    else if (n.file.toLowerCase().includes(q)) score = 4;
    else return -1;
    // Changed code before unchanged and context callers.
    if (n.context) score += 0.5;
    else if (n.state === "Unchanged") score += 0.25;
    return score;
  }

  const results = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return [];
    const scored: [number, Node][] = [];
    for (const n of nodes) {
      const r = rank(n, q);
      if (r >= 0) scored.push([r, n]);
    }
    scored.sort((a, b) => a[0] - b[0] || a[1].qualified_name.length - b[1].qualified_name.length);
    return scored.slice(0, 12).map(([, n]) => n);
  });

  $effect(() => {
    void results;
    active = 0;
  });

  function choose(n: Node | undefined) {
    if (!n) return;
    onselect(n.id);
    query = "";
    input?.blur();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "ArrowDown") {
      active = Math.min(active + 1, results.length - 1);
      e.preventDefault();
    } else if (e.key === "ArrowUp") {
      active = Math.max(active - 1, 0);
      e.preventDefault();
    } else if (e.key === "Enter") {
      choose(results[active]);
      e.preventDefault();
    } else if (e.key === "Escape") {
      query = "";
      input?.blur();
    }
  }
</script>

<div class="search">
  <input
    id="search"
    bind:this={input}
    bind:value={query}
    {onkeydown}
    type="search"
    placeholder="Search declarations  /"
    autocomplete="off"
    spellcheck="false"
    aria-label="Search declarations"
  />
  {#if results.length}
    <ul class="results" role="listbox">
      {#each results as n, i (n.id)}
        <li role="option" aria-selected={i === active}>
          <button class:active={i === active} onmousedown={(e) => (e.preventDefault(), choose(n))}>
            <span class="swatch state-{n.state}" class:context={n.context}></span>
            <span class="name">{n.qualified_name}</span>
            <span class="muted file">{n.file}</span>
          </button>
        </li>
      {/each}
    </ul>
  {:else if query.trim()}
    <div class="results muted empty">No matches</div>
  {/if}
</div>
