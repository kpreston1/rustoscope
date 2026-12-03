// Turns a PrSnapshot into what the canvas shows: file groups, visible
// declarations, "+N unchanged" chips and deduplicated edges. Pure functions,
// so the layout worker and the UI agree on ids.
import type { Edge } from "./generated/Edge";
import type { EdgeState } from "./generated/EdgeState";
import type { Node } from "./generated/Node";
import type { NodeState } from "./generated/NodeState";
import type { PrSnapshot } from "./generated/PrSnapshot";
import type { Severity } from "./generated/Severity";

export type Filters = Record<NodeState, boolean> & {
  /** Callers in files the PR does not change. */
  context: boolean;
  /** Declarations already reviewed (and unchanged since). */
  reviewed: boolean;
};

export const defaultFilters = (): Filters => ({
  Added: true,
  Removed: true,
  Modified: true,
  Unchanged: true,
  context: true,
  reviewed: true,
});

export type Item =
  | { type: "decl"; id: string; node: Node; members: Node[]; width: number; height: number }
  | { type: "chip"; id: string; file: string; hidden: number; width: number; height: number };

export interface Group {
  id: string;
  path: string;
  context: boolean;
  items: Item[];
}

export interface ViewEdge {
  id: string;
  source: string;
  target: string;
  state: EdgeState;
  inferred: boolean;
  /** Underlying snapshot edges (several when collapsed into a chip). */
  edges: Edge[];
}

export interface View {
  groups: Group[];
  edges: ViewEdge[];
  /** Visible item id for each snapshot node id (decl itself or its chip). */
  rep: Map<string, string>;
}

export const groupId = (path: string) => `file:${path}`;
export const chipId = (path: string) => `chip:${path}`;

const DECL_HEIGHT = 40;
const CHIP_HEIGHT = 28;

/**
 * Rough width so ELK can size nodes without measuring the DOM: the name plus
 * everything else on the row (kind label, line counts, field count, signal
 * badge). Room for the review tick is always kept, so marking a node never
 * changes the layout. Very long names are still cut with an ellipsis.
 */
function declWidth(n: Node, members: number, flagged: boolean): number {
  const GAP = 7;
  const chars = (text: string, px: number) => text.length * px + GAP;
  const kind = n.kind === "Function" ? "fn" : n.kind;
  let w = 10 + 10 + 5; // padding and borders
  w += chars(kind, 7);
  w += chars(n.qualified_name, 7.4);
  if (n.lines_added || n.lines_removed) w += chars(`+${n.lines_added}-${n.lines_removed}`, 6.8);
  if (members) w += chars(`${members} fields·0Δ`, 6.5);
  if (flagged) w += 16 + GAP;
  w += 16 + GAP; // review tick
  return Math.round(Math.min(420, Math.max(150, w)));
}

const STATE_RANK: Record<EdgeState, number> = { Removed: 0, Added: 1, Unchanged: 2 };

/** `reviewed`: ids marked reviewed and not stale; hidden when the filter is off. */
export function buildView(
  s: PrSnapshot,
  filters: Filters,
  expanded: Set<string>,
  reviewed: Set<string> = new Set(),
): View {
  const byFile = new Map<string, Node[]>();
  for (const n of s.nodes) {
    let list = byFile.get(n.file);
    if (!list) byFile.set(n.file, (list = []));
    list.push(n);
  }

  // Fields and properties are drawn inside their type's box: they are never
  // call targets, and listing them separately buries the functions.
  const ids = new Set(s.nodes.map((n) => n.id));
  const members = new Map<string, Node[]>();
  const flagged = new Set(s.signals.map((g) => g.node));
  for (const n of s.nodes) {
    if ((n.kind === "Field" || n.kind === "Property") && n.parent && ids.has(n.parent)) {
      let list = members.get(n.parent);
      if (!list) members.set(n.parent, (list = []));
      list.push(n);
    }
  }
  const isMember = (n: Node) => (n.kind === "Field" || n.kind === "Property") && n.parent !== null && ids.has(n.parent);

  const groups: Group[] = [];
  const rep = new Map<string, string>();
  for (const [path, nodes] of byFile) {
    const context = nodes.every((n) => n.context);
    if (context && !filters.context) continue;
    const items: Item[] = [];
    let hidden = 0;
    for (const n of nodes) {
      if (isMember(n)) continue;
      if (!n.context && !filters[n.state]) continue;
      if (!filters.reviewed && reviewed.has(n.id)) continue;
      // Unchanged declarations of changed files fold into one chip; context
      // nodes are callers and always shown.
      if (n.state === "Unchanged" && !n.context && !expanded.has(path)) {
        hidden++;
        rep.set(n.id, chipId(path));
        continue;
      }
      items.push({
        type: "decl",
        id: n.id,
        node: n,
        members: members.get(n.id) ?? [],
        width: declWidth(n, members.get(n.id)?.length ?? 0, flagged.has(n.id)),
        height: DECL_HEIGHT,
      });
      rep.set(n.id, n.id);
    }
    if (hidden > 0) {
      items.push({
        type: "chip",
        id: chipId(path),
        file: path,
        hidden,
        width: 130,
        height: CHIP_HEIGHT,
      });
    }
    if (items.length > 0) groups.push({ id: groupId(path), path, context, items });
  }

  const merged = new Map<string, ViewEdge>();
  for (const e of s.edges) {
    const source = rep.get(e.from);
    const target = rep.get(e.to);
    if (!source || !target || source === target) continue;
    const id = `${source}->${target}`;
    const inferred = e.confidence === "Inferred";
    const prev = merged.get(id);
    if (prev) {
      prev.edges.push(e);
      if (STATE_RANK[e.state] < STATE_RANK[prev.state]) prev.state = e.state;
      // Merged edges are only as certain as their weakest member.
      prev.inferred ||= inferred;
    } else {
      merged.set(id, { id, source, target, state: e.state, inferred, edges: [e] });
    }
  }
  // Members point at whatever stands for their type.
  for (const [parent, list] of members) {
    const r = rep.get(parent);
    if (r) for (const m of list) rep.set(m.id, r);
  }
  return { groups, edges: [...merged.values()], rep };
}

/** Callers and callees of one snapshot node, straight from the snapshot. */
export function neighbours(s: PrSnapshot, id: string) {
  return {
    callers: s.edges.filter((e) => e.to === id),
    callees: s.edges.filter((e) => e.from === id),
  };
}

export const SEVERITY_ORDER: Severity[] = ["High", "Medium", "Low"];

export const STATES: NodeState[] = ["Added", "Removed", "Modified", "Unchanged"];

export function reasonText(r: Node["reasons"][number]): string {
  if (typeof r === "string") {
    return {
      SignatureChanged: "signature changed",
      ReturnTypeChanged: "return type changed",
      TypeChanged: "type changed",
      BodyChanged: "body changed",
    }[r];
  }
  if ("Renamed" in r) return `renamed from ${r.Renamed.from}`;
  return `moved from ${r.Moved.from}`;
}
