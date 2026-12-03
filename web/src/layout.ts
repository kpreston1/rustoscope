// Main-thread side of the layout worker: builds the ELK graph from a View
// and returns positions. Only the newest request's answer is used: an
// identical graph reuses the last answer, and a newer request stops an
// outdated layout (ELK can't be interrupted, so the worker is replaced).
import type { ElkNode } from "elkjs/lib/elk-api";
import type { View } from "./graph";
import type { LayoutReply, LayoutRequest } from "./layout.worker";

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Group boxes are absolute; item boxes are relative to their group. */
export type Positions = Map<string, Box>;

let seq = 0;
const pending = new Map<number, (reply: LayoutReply | null) => void>();

function startWorker(): Worker {
  const w = new Worker(new URL("./layout.worker.ts", import.meta.url), { type: "module" });
  w.onmessage = (event: MessageEvent<LayoutReply>) => {
    pending.get(event.data.seq)?.(event.data);
    pending.delete(event.data.seq);
  };
  return w;
}
let worker = startWorker();

/** The last graph sent and its answer, to skip identical relayouts. */
let last: { key: string; result: Promise<Positions | null> } | null = null;

function toElk(view: View): ElkNode {
  return {
    id: "root",
    layoutOptions: {
      "elk.algorithm": "layered",
      "elk.direction": "RIGHT",
      "elk.hierarchyHandling": "INCLUDE_CHILDREN",
      "elk.layered.spacing.nodeNodeBetweenLayers": "70",
      "elk.spacing.nodeNode": "14",
      "elk.spacing.componentComponent": "40",
      "elk.layered.considerModelOrder.strategy": "NODES_AND_EDGES",
      "elk.edgeRouting": "SPLINES",
    },
    children: view.groups.map((g) => ({
      id: g.id,
      layoutOptions: { "elk.padding": "[top=34,left=12,bottom=12,right=12]" },
      children: g.items.map((i) => ({ id: i.id, width: i.width, height: i.height })),
    })),
    edges: view.edges.map((e) => ({ id: e.id, sources: [e.source], targets: [e.target] })),
  };
}

/** Resolves with null when a newer layout was requested meanwhile. */
export function layout(view: View): Promise<Positions | null> {
  const graph = toElk(view);
  const key = JSON.stringify(graph);
  if (last?.key === key) return last.result;
  if (pending.size > 0) {
    // An outdated layout is still running: drop it rather than wait.
    worker.terminate();
    worker = startWorker();
    for (const drop of pending.values()) drop(null);
    pending.clear();
  }
  const mine = ++seq;
  const request: LayoutRequest = { seq: mine, graph };
  const result = new Promise<Positions | null>((resolve, reject) => {
    pending.set(mine, (reply) => {
      if (!reply || mine !== seq) return resolve(null);
      if ("error" in reply) return reject(new Error(reply.error));
      const out: Positions = new Map();
      for (const g of reply.graph.children ?? []) {
        out.set(g.id, { x: g.x ?? 0, y: g.y ?? 0, width: g.width ?? 0, height: g.height ?? 0 });
        for (const c of g.children ?? []) {
          out.set(c.id, { x: c.x ?? 0, y: c.y ?? 0, width: c.width ?? 0, height: c.height ?? 0 });
        }
      }
      resolve(out);
    });
    worker.postMessage(request);
  });
  last = { key, result };
  // A failed layout may succeed if asked again.
  result.catch(() => {
    if (last?.key === key) last = null;
  });
  return result;
}
