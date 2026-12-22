import type { FlowNode, Position, StepSpec } from "./types";

/** Sizes of a step card, shared by the canvas, the miniature and the layout. */
export const NODE_WIDTH = 236;
export const NODE_HEAD_HEIGHT = 92;
export const PORT_HEIGHT = 28;
export const GAP_X = 72;
export const GAP_Y = 32;

/** Named ways out are listed on the card, one line each; a single one is not. */
export function portCount(catalogue: ReadonlyMap<string, StepSpec>, node: FlowNode): number {
  const outputs = catalogue.get(node.kind)?.outputs;
  if (!outputs) return 0;
  const own =
    outputs.mode === "fixed"
      ? outputs.ports.length
      : 1 + (Array.isArray(node.params[outputs.param]) ? (node.params[outputs.param] as unknown[]).length : 0);
  return own + (node.onError === "branch" ? 1 : 0);
}

export function nodeHeight(catalogue: ReadonlyMap<string, StepSpec>, node: FlowNode): number {
  const ports = portCount(catalogue, node);
  return NODE_HEAD_HEIGHT + (ports > 1 ? ports * PORT_HEIGHT + 8 : 0);
}

/**
 * The free place closest to where the step was meant to go, looking down and
 * up its column in turns. Never moves what is already there.
 */
export function freeSpot(
  catalogue: ReadonlyMap<string, StepSpec>,
  nodes: readonly FlowNode[],
  node: FlowNode,
): Position {
  const { x, y } = node.position;
  const height = nodeHeight(catalogue, node);
  const column = nodes.filter((n) => Math.abs(n.position.x - x) < NODE_WIDTH + GAP_X / 3);
  const overlaps = (at: number) =>
    column.some(
      (n) => at < n.position.y + nodeHeight(catalogue, n) + GAP_Y / 2 && n.position.y < at + height + GAP_Y / 2,
    );
  const STEP = 20;
  for (let distance = 0; distance < 20_000; distance += STEP) {
    if (!overlaps(y + distance)) return { x: Math.round(x), y: Math.round(y + distance) };
    if (!overlaps(y - distance)) return { x: Math.round(x), y: Math.round(y - distance) };
  }
  return { x: Math.round(x), y: Math.round(y) };
}

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export function flowBounds(catalogue: ReadonlyMap<string, StepSpec>, nodes: readonly FlowNode[]): Bounds {
  if (nodes.length === 0) return { x: 0, y: 0, width: NODE_WIDTH, height: NODE_HEAD_HEIGHT };
  const left = Math.min(...nodes.map((n) => n.position.x));
  const top = Math.min(...nodes.map((n) => n.position.y));
  const right = Math.max(...nodes.map((n) => n.position.x + NODE_WIDTH));
  const bottom = Math.max(...nodes.map((n) => n.position.y + nodeHeight(catalogue, n)));
  return { x: left, y: top, width: right - left, height: bottom - top };
}
