<script lang="ts">
  import type { NodeProps } from "@xyflow/svelte";

  type Data = { path: string; context: boolean; status: string | null; additions: number; deletions: number };
  let { data }: NodeProps & { data: Data } = $props();
  const slash = $derived(data.path.lastIndexOf("/"));
</script>

<div class="file" class:context={data.context}>
  <div class="file-head" title={data.path}>
    <span class="dir">{data.path.slice(0, slash + 1)}</span><span class="base">{data.path.slice(slash + 1)}</span>
    {#if data.context}
      <span class="tag">caller, unchanged</span>
    {:else if data.status}
      <span class="tag">{data.status.toLowerCase()} <span class="plus">+{data.additions}</span> <span class="minus">−{data.deletions}</span></span>
    {/if}
  </div>
</div>
