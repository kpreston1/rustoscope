// Lays out each connected part of the graph on its own, then packs the parts
// into rows. ELK can't separate components when laying out nested graphs
// (`hierarchyHandling: INCLUDE_CHILDREN`), so without this every unconnected
// file group lands in one column: a 30-file PR came out 1,500 x 22,000 px.
import type { ElkExtendedEdge, ElkNode } from "elkjs/lib/elk-api";

/** What `pack` needs from ELK; the worker passes its instance. */
export interface Layouter {
  layout(graph: ElkNode): Promise<ElkNode>;
}

/** Space between packed parts, matching `elk.spacing.componentComponent`. */
const GAP = 40;
/** Width / height the packed rows aim for: roughly a screen. */
const ASPECT = 1.6;

/** Groups of top-level children joined by edges, in first-appearance order. */
export function components(graph: ElkNode): { children: ElkNode[]; edges: ElkExtendedEdge[] }[] {
  const children = graph.children ?? [];
  const edges = graph.edges ?? [];
  // Edges name items inside groups; map every id to its top-level child.
  const top = new Map<string, number>();
  const visit = (n: ElkNode, root: number) => {
    top.set(n.id, root);
    for (const c of n.children ?? []) visit(c, root);
  };
  children.forEach((c, i) => visit(c, i));

  const parent = children.map((_, i) => i);
  const find = (i: number): number => (parent[i] === i ? i : (parent[i] = find(parent[i])));
  for (const e of edges) {
    const a = top.get(e.sources[0]);
    const b = top.get(e.targets[0]);
    if (a !== undefined && b !== undefined) parent[find(a)] = find(b);
  }

  const byRoot = new Map<number, { children: ElkNode[]; edges: ElkExtendedEdge[] }>();
  children.forEach((c, i) => {
    const root = find(i);
    let part = byRoot.get(root);
    if (!part) byRoot.set(root, (part = { children: [], edges: [] }));
    part.children.push(c);
  });
  for (const e of edges) {
    const a = top.get(e.sources[0]);
    if (a !== undefined) byRoot.get(find(a))?.edges.push(e);
  }
  return [...byRoot.values()];
}

/**
 * Lays out each component with the root's options, then shelf-packs them,
 * largest first, at the row width that fits a screen-shaped view best.
 * Returns a root whose children carry absolute positions, like a single ELK
 * run would.
 */
export async function pack(elk: Layouter, graph: ElkNode): Promise<ElkNode> {
  const parts = components(graph);
  if (parts.length <= 1) return elk.layout(graph);

  // Queue every part at once: ELK's bundled build hands each call through a
  // timer, so one-after-another calls pay that delay per part (seconds when
  // the browser throttles timers).
  const laid = await Promise.all(
    parts.map((part, i) =>
      elk.layout({
        id: `${graph.id}#${i}`,
        layoutOptions: graph.layoutOptions,
        children: part.children,
        edges: part.edges,
      }),
    ),
  );

  const size = (n: ElkNode) => ({ w: n.width ?? 0, h: n.height ?? 0 });
  // Largest area first keeps the big parts top-left; ties keep model order.
  const order = laid
    .map((n, i) => ({ n, i }))
    .sort((a, b) => size(b.n).w * size(b.n).h - size(a.n).w * size(a.n).h || a.i - b.i)
    .map(({ n }) => n);

  // Try widths from the widest part to everything side by side, and keep
  // the packing that shows largest when fitted into a screen-shaped view.
  const widest = Math.max(...order.map((n) => size(n).w));
  const total = order.reduce((a, n) => a + size(n).w + GAP, -GAP);
  let best = shelves(order, widest);
  const STEPS = 24;
  for (let k = 1; k <= STEPS; k++) {
    const tried = shelves(order, widest + ((total - widest) * k) / STEPS);
    if (fit(tried) > fit(best)) best = tried;
  }

  const children: ElkNode[] = [];
  order.forEach((n, i) => {
    const at = best.at[i];
    // Each part's groups are relative to the part; shift them into place.
    for (const c of n.children ?? []) children.push({ ...c, x: (c.x ?? 0) + at.x, y: (c.y ?? 0) + at.y });
  });
  return { id: graph.id, children, width: best.width, height: best.height };
}

interface Packing {
  at: { x: number; y: number }[];
  width: number;
  height: number;
}

/** Zoom at which the packing fits a view of shape `ASPECT`; bigger is better. */
function fit(p: Packing): number {
  return Math.min(ASPECT / Math.max(p.width, 1), 1 / Math.max(p.height, 1));
}

/**
 * Skyline packing within `rowWidth`: each part goes at the lowest spot where
 * it fits (leftmost on ties), so small parts fill the space beside and under
 * bigger ones instead of starting a new row.
 */
function shelves(parts: ElkNode[], rowWidth: number): Packing {
  // The skyline: covered x ranges and how far down each is filled.
  let sky: { x: number; w: number; y: number }[] = [{ x: 0, w: Infinity, y: 0 }];
  const at: { x: number; y: number }[] = [];
  let width = 0;
  let height = 0;
  for (const n of parts) {
    const w = (n.width ?? 0) + GAP;
    const h = (n.height ?? 0) + GAP;
    let spot = { x: 0, y: Infinity };
    for (const start of sky) {
      const x = start.x;
      // Parts wider than the row still get placed, at the left edge.
      if (x > 0 && x + w - GAP > rowWidth + 0.5) break;
      let y = 0;
      for (const seg of sky) if (seg.x < x + w && x < seg.x + seg.w) y = Math.max(y, seg.y);
      if (y < spot.y) spot = { x, y };
    }
    at.push(spot);
    width = Math.max(width, spot.x + w - GAP);
    height = Math.max(height, spot.y + h - GAP);
    // Raise the skyline over [x, x + w).
    const from = spot.x;
    const to = spot.x + w;
    const next: typeof sky = [];
    for (const seg of sky) {
      const end = seg.x + seg.w;
      if (end <= from || seg.x >= to) next.push(seg);
      else {
        if (seg.x < from) next.push({ x: seg.x, w: from - seg.x, y: seg.y });
        if (end > to) next.push({ x: to, w: end - to, y: seg.y });
      }
    }
    next.push({ x: from, w: to - from, y: spot.y + h });
    sky = next.sort((a, b) => a.x - b.x);
  }
  return { at, width, height };
}
