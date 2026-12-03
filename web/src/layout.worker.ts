// ELK layered layout, off the main thread so pan/zoom never stalls.
import ELK from "elkjs/lib/elk.bundled.js";
import type { ElkNode } from "elkjs/lib/elk-api";
import { pack } from "./pack";

export interface LayoutRequest {
  seq: number;
  graph: ElkNode;
}

export type LayoutReply = { seq: number; graph: ElkNode } | { seq: number; error: string };

const elk = new ELK();

self.onmessage = async (event: MessageEvent<LayoutRequest>) => {
  const { seq, graph } = event.data;
  try {
    const out = await pack(elk, graph);
    self.postMessage({ seq, graph: out } satisfies LayoutReply);
  } catch (err) {
    self.postMessage({ seq, error: String(err) } satisfies LayoutReply);
  }
};
