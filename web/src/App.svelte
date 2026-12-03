<script lang="ts">
  import { SvelteFlowProvider } from "@xyflow/svelte";
  import { loadGraph } from "./api";
  import Review from "./Review.svelte";

  const graph = loadGraph();
  graph.then((s) => (document.title = `#${s.pr.number} ${s.pr.title} · Rustoscope`)).catch(() => {});
</script>

{#await graph}
  <div class="splash">Loading PR graph…</div>
{:then snapshot}
  <SvelteFlowProvider>
    <Review {snapshot} />
  </SvelteFlowProvider>
{:catch err}
  <div class="splash error">
    <h1>Could not load the PR</h1>
    <p>{err.message}</p>
  </div>
{/await}
