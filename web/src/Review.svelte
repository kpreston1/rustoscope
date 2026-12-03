<script lang="ts">
  import {
    Background,
    Controls,
    MarkerType,
    MiniMap,
    SvelteFlow,
    useSvelteFlow,
    type Edge as FlowEdge,
    type Node as FlowNode,
  } from "@xyflow/svelte";
  import { tick } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import ChipNode from "./ChipNode.svelte";
  import DeclNode from "./DeclNode.svelte";
  import Details from "./Details.svelte";
  import FileNode from "./FileNode.svelte";
  import type { PrSnapshot } from "./generated/PrSnapshot";
  import type { Severity } from "./generated/Severity";
  import { buildView, chipId, defaultFilters, type Filters } from "./graph";
  import { layout, type Positions } from "./layout";
  import Rail from "./Rail.svelte";

  let { snapshot }: { snapshot: PrSnapshot } = $props();
  const flow = useSvelteFlow();

  const nodeTypes = { decl: DeclNode, file: FileNode, chip: ChipNode };

  let filters: Filters = $state(defaultFilters());
  const expanded = new SvelteSet<string>();
  let selected: string | null = $state(null);
  let positions: Positions | null = $state.raw(null);
  let layoutError: string | null = $state(null);
  let layoutMs = $state(0);
  /** Node to centre on once the next layout lands. */
  let pendingCenter: string | null = null;

  const view = $derived(buildView(snapshot, filters, expanded));
  const nodeById = $derived(new Map(snapshot.nodes.map((n) => [n.id, n])));
  const fileById = $derived(new Map(snapshot.files.map((f) => [f.path, f])));
  // Worst signal per node, for the badge.
  const severity = $derived.by(() => {
    const out = new Map<string, Severity>();
    for (const s of snapshot.signals) if (!out.has(s.node)) out.set(s.node, s.severity);
    return out;
  });

  $effect(() => {
    const v = view;
    const started = performance.now();
    layout(v).then(
      (p) => {
        if (!p) return;
        layoutMs = Math.round(performance.now() - started);
        layoutError = null;
        positions = p;
        if (pendingCenter) {
          const id = pendingCenter;
          pendingCenter = null;
          requestAnimationFrame(() => center(id));
        }
      },
      (err: Error) => (layoutError = err.message),
    );
  });

  // The selected node's visible item and its direct neighbours.
  const focus = $derived.by(() => {
    if (!selected) return null;
    const item = view.rep.get(selected);
    if (!item) return null;
    const ids = new Set([item]);
    const edges = new Set<string>();
    for (const e of view.edges) {
      if (e.source === item || e.target === item) {
        ids.add(e.source);
        ids.add(e.target);
        edges.add(e.id);
      }
    }
    return { item, ids, edges };
  });

  const nodes: FlowNode[] = $derived.by(() => {
    const p = positions;
    if (!p) return [];
    const out: FlowNode[] = [];
    for (const g of view.groups) {
      const box = p.get(g.id);
      if (!box) continue;
      const file = fileById.get(g.path);
      out.push({
        id: g.id,
        type: "file",
        position: { x: box.x, y: box.y },
        width: box.width,
        height: box.height,
        data: {
          path: g.path,
          context: g.context,
          status: file?.status ?? null,
          additions: file?.additions ?? 0,
          deletions: file?.deletions ?? 0,
        },
        selectable: false,
        zIndex: -1,
      });
      for (const item of g.items) {
        const b = p.get(item.id);
        if (!b) continue;
        const dim = focus !== null && !focus.ids.has(item.id);
        const base = {
          id: item.id,
          parentId: g.id,
          position: { x: b.x, y: b.y },
          width: item.width,
          height: item.height,
          class: [dim && "dim", focus?.item === item.id && "focused"],
        };
        out.push(
          item.type === "decl"
            ? {
                ...base,
                type: "decl",
                data: { decl: item.node, members: item.members, severity: severity.get(item.id) ?? null },
              }
            : { ...base, type: "chip", data: { hidden: item.hidden } },
        );
      }
    }
    return out;
  });

  const COLORS = { Added: "var(--added)", Removed: "var(--removed)", Unchanged: "var(--edge)" };

  const edges: FlowEdge[] = $derived(
    positions
      ? view.edges.map((e) => {
          const lit = focus?.edges.has(e.id) ?? false;
          return {
            id: e.id,
            source: e.source,
            target: e.target,
            class: [`e-${e.state}`, e.inferred && "inferred", focus && !lit && "dim", lit && "lit"],
            label: e.inferred && lit ? "inferred" : undefined,
            markerEnd: { type: MarkerType.ArrowClosed, color: COLORS[e.state], width: 16, height: 16 },
            selectable: false,
          } satisfies FlowEdge;
        })
      : [],
  );

  function center(id: string) {
    const item = view.rep.get(id);
    if (!item || !positions) return;
    const box = positions.get(item);
    const groupBox = [...view.groups].find((g) => g.items.some((i) => i.id === item));
    const parent = groupBox && positions.get(groupBox.id);
    if (!box || !parent) return;
    flow.setCenter(parent.x + box.x + box.width / 2, parent.y + box.y + box.height / 2, {
      zoom: Math.max(flow.getZoom(), 1),
      duration: 300,
    });
  }

  /** Select a node, making it visible first if filters or a chip hide it. */
  function reveal(id: string) {
    const n = nodeById.get(id);
    if (!n) return;
    selected = id;
    let changed = false;
    if (n.context && !filters.context) {
      filters.context = true;
      changed = true;
    }
    if (!n.context && !filters[n.state]) {
      filters[n.state] = true;
      changed = true;
    }
    if (n.state === "Unchanged" && !n.context && !expanded.has(n.file)) {
      expanded.add(n.file);
      changed = true;
    }
    // Wait for the details panel to open (it narrows the canvas) before
    // centring, or the node ends up under the panel.
    if (changed) pendingCenter = id;
    else tick().then(() => requestAnimationFrame(() => center(id)));
  }

  function toggleExpanded(path: string) {
    if (expanded.has(path)) expanded.delete(path);
    else expanded.add(path);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") selected = null;
  }
</script>

<svelte:window {onkeydown} />

<div class="review">
  <Rail {snapshot} bind:filters {expanded} {layoutMs} onselect={reveal} />
  <main class="canvas">
    {#if layoutError}
      <div class="banner error">Layout failed: {layoutError}</div>
    {:else if !positions}
      <div class="banner">Laying out {snapshot.nodes.length} declarations…</div>
    {/if}
    <SvelteFlow
      {nodes}
      {edges}
      {nodeTypes}
      fitView
      minZoom={0.05}
      maxZoom={2.5}
      nodesDraggable={false}
      nodesConnectable={false}
      elementsSelectable={false}
      onlyRenderVisibleElements={snapshot.nodes.length > 300}
      colorMode="system"
      proOptions={{ hideAttribution: true }}
      onnodeclick={({ node }) => {
        if (node.type === "chip") toggleExpanded(node.id.slice(chipId("").length));
        else if (node.type === "decl") selected = node.id;
      }}
      onpaneclick={() => (selected = null)}
    >
      <Background gap={24} />
      <Controls showLock={false} />
      <MiniMap pannable zoomable nodeStrokeWidth={2} />
    </SvelteFlow>
  </main>
  {#if selected && nodeById.get(selected)}
    <Details
      {snapshot}
      node={nodeById.get(selected)!}
      onselect={reveal}
      onclose={() => (selected = null)}
    />
  {/if}
</div>
