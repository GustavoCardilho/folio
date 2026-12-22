import { Graph, layout } from "@dagrejs/dagre";

import { GAP_X, GAP_Y, NODE_WIDTH, nodeHeight } from "./geometry";
import { outputPorts, readingOrder, type Catalogue } from "./graph";
import type { Flow, Position } from "./types";

/** Tidy the whole flow from left to right, keeping the start where it is. */
export function tidyPositions(catalogue: Catalogue, flow: Flow): Map<string, Position> {
  const order = readingOrder(catalogue, flow);
  const graph = new Graph({ multigraph: true });
  graph.setGraph({ rankdir: "LR", nodesep: GAP_Y, ranksep: GAP_X, marginx: 0, marginy: 0 });
  graph.setDefaultEdgeLabel(() => ({}));
  for (const node of order) {
    graph.setNode(node.id, { width: NODE_WIDTH, height: nodeHeight(catalogue, node) });
  }
  const known = new Set(flow.nodes.map((n) => n.id));
  // Lines are added in the order of the ways out, which is the order they stack.
  for (const node of order) {
    const ports = outputPorts(catalogue, node).map((p) => p.id);
    flow.edges
      .filter((e) => e.from === node.id && known.has(e.to))
      .sort((a, b) => ports.indexOf(a.output) - ports.indexOf(b.output))
      .forEach((e) => graph.setEdge(e.from, e.to, {}, e.output));
  }
  layout(graph);

  const placed = new Map<string, Position>();
  for (const node of flow.nodes) {
    const { x, y, height } = graph.node(node.id) as { x: number; y: number; height: number };
    placed.set(node.id, { x: x - NODE_WIDTH / 2, y: y - height / 2 });
  }
  if (upsideDown(catalogue, flow, placed)) {
    for (const node of flow.nodes) {
      const at = placed.get(node.id)!;
      placed.set(node.id, { x: at.x, y: -at.y - nodeHeight(catalogue, node) });
    }
  }
  const anchor = flow.nodes[0];
  const moved = anchor && placed.get(anchor.id);
  if (!anchor || !moved) return placed;
  const dx = anchor.position.x - moved.x;
  const dy = anchor.position.y - moved.y;
  for (const [id, at] of placed) {
    placed.set(id, { x: Math.round(at.x + dx), y: Math.round(at.y + dy) });
  }
  return placed;
}

/** The layout has no opinion on which branch goes on top; the ways out do. */
function upsideDown(catalogue: Catalogue, flow: Flow, placed: ReadonlyMap<string, Position>): boolean {
  let balance = 0;
  for (const node of flow.nodes) {
    const ports = outputPorts(catalogue, node).map((p) => p.id);
    const branches = flow.edges
      .filter((e) => e.from === node.id && placed.has(e.to))
      .sort((a, b) => ports.indexOf(a.output) - ports.indexOf(b.output));
    for (let i = 1; i < branches.length; i += 1) {
      balance += Math.sign(placed.get(branches[i].to)!.y - placed.get(branches[i - 1].to)!.y);
    }
  }
  return balance < 0;
}

/** Flows from the chat or the terminal may come with every step in one place. */
export function needsTidying(flow: Flow): boolean {
  const places = new Set(flow.nodes.map((n) => `${Math.round(n.position.x / 40)}:${Math.round(n.position.y / 40)}`));
  return flow.nodes.length > 1 && places.size < flow.nodes.length;
}
