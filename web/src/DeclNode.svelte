<script lang="ts">
  import { Handle, Position, type NodeProps } from "@xyflow/svelte";
  import type { Node as Decl } from "./generated/Node";
  import type { Severity } from "./generated/Severity";

  type Data = { decl: Decl; members: Decl[]; severity: Severity | null; review: "done" | "stale" | null };
  let { data }: NodeProps & { data: Data } = $props();
  const d = $derived(data.decl);
  const kind = $derived(d.kind === "Function" ? "fn" : d.kind.toLowerCase());
  // Changed members are worth a hint on the type's box.
  const changedMembers = $derived(data.members.filter((m) => m.state !== "Unchanged").length);
</script>

<div class="decl state-{d.state}" class:context={d.context} class:reviewed={data.review === "done"} title={d.head?.signature ?? d.base?.signature}>
  <Handle type="target" position={Position.Left} isConnectable={false} />
  <span class="kind">{kind}</span>
  <span class="name">{d.qualified_name}</span>
  {#if d.lines_added || d.lines_removed}
    <span class="delta"><span class="plus">+{d.lines_added}</span><span class="minus">−{d.lines_removed}</span></span>
  {/if}
  {#if data.members.length}
    <span class="members" title="{data.members.length} fields, {changedMembers} changed">
      {data.members.length} fields{#if changedMembers}<span class="changed">·{changedMembers}Δ</span>{/if}
    </span>
  {/if}
  {#if data.review === "done"}
    <span class="review-mark" title="Reviewed">✓</span>
  {:else if data.review === "stale"}
    <span class="review-mark stale" title="Changed since you reviewed it">✓!</span>
  {/if}
  {#if data.severity}<span class="flag sev-{data.severity}" title="{data.severity} severity signal">!</span>{/if}
  <Handle type="source" position={Position.Right} isConnectable={false} />
</div>
