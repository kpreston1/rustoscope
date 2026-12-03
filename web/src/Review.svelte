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
  import CodePanel from "./CodePanel.svelte";
  import { loadReview, loadSince, openInEditor, setReviewed } from "./api";
  import type { ChangedSince } from "./generated/ChangedSince";
  import type { ReviewMark } from "./generated/ReviewMark";
  import type { ReviewState } from "./generated/ReviewState";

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

  // Review marks by node id. Loaded once, then replaced by each update's reply.
  let marks: Map<string, ReviewMark> = $state.raw(new Map());
  let savedTo: string | null = $state(null);
  function applyReview(r: ReviewState) {
    marks = new Map(r.marks.map((m) => [m.node, m]));
    savedTo = r.saved_to;
  }
  loadReview().then(
    (r) => {
      applyReview(r);
      // Open on "new since my last review" when there is something new.
      if (compare === null && lastReviewSha) compare = lastReviewSha;
    },
    (err: Error) => notify(`Could not load review marks: ${err.message}`, true),
  );
  /** Reviewed and unchanged since. */
  const done = $derived(new Set([...marks.values()].filter((m) => !m.stale).map((m) => m.node)));

  // Interdiff: compare the head with an earlier commit and fade what has
  // not changed since. `null` compares with the base (the whole PR).
  let compare: string | null = $state(null);
  let since: ChangedSince | null = $state.raw(null);
  let sinceLoading = $state(false);
  /** Head the reviewer last marked at, if it is not the current head. */
  const lastReviewSha = $derived.by(() => {
    let last: ReviewMark | null = null;
    for (const m of marks.values()) if (!last || m.reviewed_at_ms > last.reviewed_at_ms) last = m;
    return last && last.head_sha !== snapshot.pr.head_sha ? last.head_sha : null;
  });
  $effect(() => {
    const sha = compare;
    since = null;
    if (!sha) return;
    sinceLoading = true;
    loadSince(sha).then(
      (r) => {
        if (compare !== sha) return;
        since = r;
        sinceLoading = false;
        if (!r.available) notify(`Commit ${sha.slice(0, 7)} is not in the local repository; showing the whole PR.`, true);
      },
      (err: Error) => {
        if (compare !== sha) return;
        sinceLoading = false;
        notify(`Could not compare with ${sha.slice(0, 7)}: ${err.message}`, true);
      },
    );
  });
  /** Nodes changed since `compare`; null when showing the whole PR. */
  const fresh = $derived(since?.available ? new Set(since.nodes) : null);

  const view = $derived(buildView(snapshot, filters, expanded, done));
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
        // A reused layout (same graph) keeps the time of the real one.
        if (p !== positions) layoutMs = Math.round(performance.now() - started);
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
        // Unchanged since the compared commit: a type counts as changed when
        // one of its folded fields did.
        const old =
          fresh !== null &&
          (item.type === "chip" ||
            (!item.node.context && !fresh.has(item.id) && !item.members.some((m) => fresh.has(m.id))));
        const base = {
          id: item.id,
          parentId: g.id,
          position: { x: b.x, y: b.y },
          width: item.width,
          height: item.height,
          class: [dim && "dim", !dim && old && "old", focus?.item === item.id && "focused"],
        };
        out.push(
          item.type === "decl"
            ? {
                ...base,
                type: "decl",
                data: {
                  decl: item.node,
                  members: item.members,
                  severity: severity.get(item.id) ?? null,
                  review: marks.get(item.id) ? (marks.get(item.id)!.stale ? "stale" : "done") : null,
                },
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
    if (!filters.reviewed && done.has(id)) {
      filters.reviewed = true;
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

  let codeOpen = $state(false);
  let showHelp = $state(false);
  let toast: { text: string; warn?: boolean } | null = $state(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  function notify(text: string, warn = false) {
    toast = { text, warn };
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), warn ? 8000 : 3500);
  }

  const selectedNode = $derived(selected ? nodeById.get(selected) : undefined);

  async function openSelected() {
    const n = selectedNode;
    if (!n?.head) {
      notify("Removed code has no file to open; use the base view.", true);
      return;
    }
    try {
      const r = await openInEditor({ path: n.head.path, line: n.head.start_line });
      notify(r.warning ? `${r.command}\n${r.warning}` : r.command, r.warning !== null);
    } catch (err) {
      notify(`Could not open the editor: ${(err as Error).message}`, true);
    }
  }

  // Review order for j/k: flagged nodes first (most severe first), then the
  // rest of the changed declarations by file and line.
  const order = $derived.by(() => {
    const seen = new Set<string>();
    const out: string[] = [];
    for (const s of snapshot.signals) {
      if (!seen.has(s.node)) {
        seen.add(s.node);
        out.push(s.node);
      }
    }
    const rest = snapshot.nodes
      .filter(
        (n) =>
          !n.context &&
          n.state !== "Unchanged" &&
          n.kind !== "Field" &&
          n.kind !== "Property" &&
          !seen.has(n.id),
      )
      .sort(
        (a, b) =>
          a.file.localeCompare(b.file) ||
          (a.head ?? a.base)!.start_line - (b.head ?? b.base)!.start_line,
      );
    for (const n of rest) out.push(n.id);
    return out;
  });

  /** What j/k walk: the review order, narrowed to nodes changed since the
   * compared commit. */
  const walk = $derived(fresh ? order.filter((id) => fresh.has(id)) : order);

  const progress = $derived({
    total: order.length,
    done: order.filter((id) => done.has(id)).length,
    stale: order.filter((id) => marks.get(id)?.stale).length,
  });

  /** Next node in review order, skipping reviewed ones while any remain. */
  function step(delta: number) {
    const list = walk;
    const n = list.length;
    if (n === 0) return;
    const at = selected ? list.indexOf(selected) : -1;
    const skipDone = list.some((id) => !done.has(id));
    for (let i = 1; i <= n; i++) {
      const idx = at < 0 ? (delta > 0 ? i - 1 : n - i) : (((at + delta * i) % n) + n) % n;
      if (!skipDone || !done.has(list[idx])) {
        reveal(list[idx]);
        return;
      }
    }
  }

  /** `r`: mark the selection reviewed (or unmark it) and move on. */
  async function toggleReviewed() {
    const id = selected;
    if (!id) return;
    const mark = marks.get(id);
    const reviewed = !mark || mark.stale;
    try {
      applyReview(await setReviewed([id], reviewed));
      if (reviewed && selected === id && walk.includes(id)) step(1);
    } catch (err) {
      notify(`Could not save the review mark: ${(err as Error).message}`, true);
    }
  }

  /** Keys typed into a field (or the code panel) are not shortcuts. */
  function typing(target: EventTarget | null) {
    if (!(target instanceof HTMLElement)) return false;
    return (
      target.tagName === "INPUT" ||
      target.tagName === "TEXTAREA" ||
      target.isContentEditable ||
      target.closest(".cm-editor") !== null
    );
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (e.key === "Escape") {
      if (showHelp) showHelp = false;
      else if (codeOpen) codeOpen = false;
      else selected = null;
      return;
    }
    if (typing(e.target)) return;
    switch (e.key) {
      case "j":
        step(1);
        break;
      case "k":
        step(-1);
        break;
      case "/":
        document.getElementById("search")?.focus();
        break;
      case "Enter":
        if (selected) codeOpen = !codeOpen;
        break;
      case "e":
        if (selected) openSelected();
        break;
      case "r":
        toggleReviewed();
        break;
      case "?":
        showHelp = !showHelp;
        break;
      default:
        return;
    }
    e.preventDefault();
  }
</script>

<svelte:window {onkeydown} />

<div class="review" class:code-open={codeOpen && selectedNode}>
  <Rail
    {snapshot}
    bind:filters
    bind:compare
    {expanded}
    {layoutMs}
    {progress}
    {done}
    {savedTo}
    {lastReviewSha}
    changedSince={fresh ? walk.length : null}
    {sinceLoading}
    onselect={reveal}
  />
  <main class="canvas" class:with-code={codeOpen && selectedNode}>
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
    {#if codeOpen && selectedNode}
      <CodePanel
        node={selectedNode}
        file={fileById.get(selectedNode.file)}
        onclose={() => (codeOpen = false)}
        onopen={openSelected}
      />
    {/if}
    {#if toast}
      <div class="toast" class:warn={toast.warn} role="status">{toast.text}</div>
    {/if}
    <button class="help-hint" onclick={() => (showHelp = !showHelp)} title="Keyboard shortcuts (?)">?</button>
    {#if showHelp}
      <div class="help" role="dialog" aria-label="Keyboard shortcuts">
        <h3>Keyboard</h3>
        <dl>
          <dt>j / k</dt><dd>next / previous unreviewed declaration (flagged first; only changed ones when comparing)</dd>
          <dt>/</dt><dd>search</dd>
          <dt>Enter</dt><dd>show / hide code</dd>
          <dt>e</dt><dd>open in editor</dd>
          <dt>r</dt><dd>mark reviewed and go to the next one (again to unmark)</dd>
          <dt>Esc</dt><dd>close code, then clear selection</dd>
          <dt>?</dt><dd>this help</dd>
        </dl>
      </div>
    {/if}
  </main>
  {#if selected && nodeById.get(selected)}
    <Details
      {snapshot}
      node={nodeById.get(selected)!}
      onselect={reveal}
      onclose={() => (selected = null)}
      oncode={() => (codeOpen = !codeOpen)}
      onopen={openSelected}
      {codeOpen}
      mark={marks.get(selectedNode!.id) ?? null}
      ontoggle={toggleReviewed}
    />
  {/if}
</div>
