<script lang="ts">
  import type { Edge } from "./generated/Edge";
  import type { Node } from "./generated/Node";
  import type { PrSnapshot } from "./generated/PrSnapshot";
  import { neighbours, reasonText } from "./graph";

  let {
    snapshot,
    node,
    onselect,
    onclose,
    oncode,
    onopen,
    codeOpen,
  }: {
    snapshot: PrSnapshot;
    node: Node;
    onselect: (id: string) => void;
    onclose: () => void;
    oncode: () => void;
    onopen: () => void;
    codeOpen: boolean;
  } = $props();

  const byId = $derived(new Map(snapshot.nodes.map((n) => [n.id, n])));
  const links = $derived(neighbours(snapshot, node.id));
  const signals = $derived(snapshot.signals.filter((s) => s.node === node.id));
  const members = $derived(
    snapshot.nodes.filter((n) => n.parent === node.id && (n.kind === "Field" || n.kind === "Property")),
  );
  const span = $derived(node.head ?? node.base);
  const signatureChanged = $derived(
    node.base && node.head && node.base.signature !== node.head.signature,
  );

  function site(e: Edge) {
    const s = e.call_sites[0];
    if (!s) return "";
    const more = e.call_sites.length > 1 ? ` +${e.call_sites.length - 1}` : "";
    return `${s.path}:${s.line}${more}`;
  }
</script>

{#snippet edgeList(title: string, list: Edge[], other: (e: Edge) => string)}
  <section>
    <h3>{title} <span class="count">{list.length}</span></h3>
    {#if list.length === 0}<p class="muted">None found in changed or scanned files.</p>{/if}
    <ul class="links">
      {#each list as e (e.id)}
        {@const n = byId.get(other(e))}
        {#if n}
          <li>
            <button class="link-row" onclick={() => onselect(n.id)}>
              <span class="swatch state-{n.state}" class:context={n.context}></span>
              <span class="name">{n.qualified_name}</span>
              {#if e.confidence === "Inferred"}<span class="tag inferred">inferred</span>{/if}
              {#if e.state !== "Unchanged"}<span class="tag e-{e.state}">{e.state.toLowerCase()}</span>{/if}
            </button>
            <span class="site muted">{site(e)}</span>
          </li>
        {/if}
      {/each}
    </ul>
  </section>
{/snippet}

<aside class="details">
  <header>
    <button class="close" onclick={onclose} aria-label="Close details">×</button>
    <div class="muted">{node.kind.toLowerCase()} · {node.lang}</div>
    <h2>{node.qualified_name}</h2>
    <div class="state-line">
      <span class="pill state-{node.state}">{node.state.toLowerCase()}</span>
      {#if node.context}<span class="pill">caller in unchanged file</span>{/if}
      {#each node.reasons as r (reasonText(r))}<span class="pill subtle">{reasonText(r)}</span>{/each}
    </div>
    {#if span}
      <div class="muted loc">
        {span.path}:{span.start_line}–{span.end_line}
        {#if node.lines_added || node.lines_removed}
          · <span class="plus">+{node.lines_added}</span> <span class="minus">−{node.lines_removed}</span>
        {/if}
      </div>
    {/if}
  </header>

  <div class="actions">
    <button class="small" onclick={oncode}>{codeOpen ? "Hide code" : "View code"} <kbd>↵</kbd></button>
    <button class="small" onclick={onopen} disabled={!node.head}>Open in editor <kbd>e</kbd></button>
  </div>

  {#each signals as s (s.kind)}
    <div class="signal-box sev-{s.severity}">{s.message}</div>
  {/each}

  <section>
    {#if signatureChanged}
      <h3>Signature</h3>
      <pre class="sig removed">{node.base?.signature}</pre>
      <pre class="sig added">{node.head?.signature}</pre>
    {:else if span}
      <h3>Signature</h3>
      <pre class="sig">{span.signature}</pre>
    {/if}
  </section>

  {#if members.length}
    <section>
      <h3>Fields <span class="count">{members.length}</span></h3>
      <ul class="links">
        {#each members as m (m.id)}
          <li class="member">
            <span class="swatch state-{m.state}"></span>
            <code class:removed={m.state === "Removed"}>{(m.head ?? m.base)?.signature ?? m.name}</code>
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  {@render edgeList("Called by", links.callers, (e) => e.from)}
  {@render edgeList("Calls", links.callees, (e) => e.to)}
</aside>
