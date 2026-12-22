import {
  ERROR_OUTPUT,
  MAX_NODES,
  type Choice,
  type Flow,
  type FlowEdge,
  type FlowNode,
  type ItemKind,
  type OutputProduces,
  type Params,
  type Position,
  type StepSpec,
} from "./types";
import { NODE_WIDTH, GAP_X, freeSpot, nodeHeight } from "./geometry";

/**
 * Pure edits and rules of a flow: what connects to what, and what the flow
 * looks like after each edit. The connection rules mirror
 * `crates/folio-flow/src/catalogue.rs`, which has the last word when saving.
 */

const ALL_KINDS: ItemKind[] = ["pdf", "note", "text"];

export type Catalogue = ReadonlyMap<string, StepSpec>;

export function indexCatalogue(steps: readonly StepSpec[]): Catalogue {
  return new Map(steps.map((step) => [step.kind, step]));
}

export interface Port {
  id: string;
  /** The user's own words, for the answers of "Decidir com IA". */
  label?: string;
  isError: boolean;
  produces: ItemKind[];
}

export function isTrigger(catalogue: Catalogue, node: FlowNode): boolean {
  return catalogue.get(node.kind)?.group === "trigger";
}

export function choicesOf(params: Params, param = "choices"): Choice[] {
  const raw = params[param];
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (entry: Partial<Choice> | null): entry is Choice =>
      typeof entry === "object" && typeof entry?.id === "string" && typeof entry.label === "string",
  );
}

/** A type check on "Se" tells what each side can carry. */
function narrowIf(node: FlowNode, port: string, incoming: ItemKind[]): ItemKind[] {
  const { field, op, value } = node.params;
  if (node.kind !== "logic.if" || field !== "type") return incoming;
  if (op !== "equals" && op !== "not_equals") return incoming;
  if (!ALL_KINDS.includes(value as ItemKind)) return incoming;
  const wantMatch = (op === "equals") === (port === "yes");
  const kept = incoming.filter((kind) => (kind === value) === wantMatch);
  return kept.length > 0 ? kept : incoming;
}

export function outputPorts(catalogue: Catalogue, node: FlowNode, incoming: readonly ItemKind[] = []): Port[] {
  const spec = catalogue.get(node.kind);
  if (!spec) return [];
  const through = incoming.length > 0 ? [...incoming] : ALL_KINDS;
  const kinds = (produces: OutputProduces) => (produces.kind === "fixed" ? produces.types : through);
  const ports: Port[] = [];
  const { outputs } = spec;
  if (outputs.mode === "fixed") {
    for (const port of outputs.ports) {
      ports.push({
        id: port.id,
        isError: false,
        produces: port.produces.kind === "fixed" ? port.produces.types : narrowIf(node, port.id, through),
      });
    }
  } else {
    for (const choice of choicesOf(node.params, outputs.param)) {
      ports.push({ id: choice.id, label: choice.label, isError: false, produces: kinds(outputs.produces) });
    }
    ports.push({ id: outputs.fallback_id, isError: false, produces: kinds(outputs.produces) });
  }
  if (spec.group !== "trigger" && node.onError === "branch") {
    ports.push({ id: ERROR_OUTPUT, isError: true, produces: through });
  }
  return ports;
}

/** Which kinds of item may reach each step. */
export function incomingKinds(catalogue: Catalogue, flow: Flow): Map<string, ItemKind[]> {
  const nodes = new Map(flow.nodes.map((node) => [node.id, node]));
  const sets = new Map(flow.nodes.map((node) => [node.id, new Set<ItemKind>()]));
  const list = (id: string) => ALL_KINDS.filter((kind) => sets.get(id)?.has(kind));
  for (let round = 0; round <= flow.nodes.length; round += 1) {
    let changed = false;
    for (const edge of flow.edges) {
      const source = nodes.get(edge.from);
      const target = sets.get(edge.to);
      if (!source || !target) continue;
      const port = outputPorts(catalogue, source, list(edge.from)).find((p) => p.id === edge.output);
      for (const kind of port?.produces ?? []) {
        if (target.has(kind)) continue;
        target.add(kind);
        changed = true;
      }
    }
    if (!changed) break;
  }
  return new Map(flow.nodes.map((node) => [node.id, list(node.id)]));
}

export function portsOf(catalogue: Catalogue, flow: Flow, nodeId: string): Port[] {
  const node = flow.nodes.find((n) => n.id === nodeId);
  return node ? outputPorts(catalogue, node, incomingKinds(catalogue, flow).get(nodeId)) : [];
}

/** Every step after `from`, however far. */
export function downstream(edges: readonly FlowEdge[], from: string): Set<string> {
  return walk(from, (id) => edges.filter((e) => e.from === id).map((e) => e.to));
}

/** Every step before `to`, however far. */
export function upstream(edges: readonly FlowEdge[], to: string): Set<string> {
  return walk(to, (id) => edges.filter((e) => e.to === id).map((e) => e.from));
}

function walk(start: string, next: (id: string) => string[]): Set<string> {
  const seen = new Set<string>();
  const queue = [start];
  while (queue.length > 0) {
    for (const id of next(queue.pop()!)) {
      if (seen.has(id)) continue;
      seen.add(id);
      queue.push(id);
    }
  }
  return seen;
}

export type Refusal =
  | { code: "missing" }
  | { code: "self_loop" }
  | { code: "target_is_trigger" }
  | { code: "duplicate" }
  | { code: "cycle" }
  | { code: "incompatible"; produced: ItemKind[]; accepted: ItemKind[] };

/** Why `(from, output) -> to` cannot be drawn, or `null` when it can. */
export function refuseConnection(
  catalogue: Catalogue,
  flow: Flow,
  { from, output, to }: FlowEdge,
): Refusal | null {
  const source = flow.nodes.find((n) => n.id === from);
  const target = flow.nodes.find((n) => n.id === to);
  const accepts = target && catalogue.get(target.kind);
  if (!source || !target || !accepts) return { code: "missing" };
  if (from === to) return { code: "self_loop" };
  if (accepts.group === "trigger") return { code: "target_is_trigger" };
  if (flow.edges.some((e) => e.from === from && e.output === output && e.to === to)) {
    return { code: "duplicate" };
  }
  const port = portsOf(catalogue, flow, from).find((p) => p.id === output);
  if (!port) return { code: "missing" };
  if (downstream(flow.edges, to).has(from)) return { code: "cycle" };
  if (!port.produces.some((kind) => accepts.input.accepts.includes(kind))) {
    return { code: "incompatible", produced: port.produces, accepted: accepts.input.accepts };
  }
  return null;
}

/**
 * The steps that fit after an output, in catalogue order. With `before`, only
 * those that also lead on to that step, for the "+" in the middle of a line.
 */
export function stepsThatFit(
  catalogue: Catalogue,
  flow: Flow,
  from: string,
  output: string,
  before?: string,
): StepSpec[] {
  const port = portsOf(catalogue, flow, from).find((p) => p.id === output);
  if (!port) return [];
  const target = before === undefined ? undefined : flow.nodes.find((n) => n.id === before);
  const wanted = target && catalogue.get(target.kind)?.input.accepts;
  return [...catalogue.values()].filter((spec) => {
    if (spec.group === "trigger") return false;
    const taken = port.produces.filter((kind) => spec.input.accepts.includes(kind));
    if (taken.length === 0) return false;
    if (!wanted) return true;
    const first = outputPorts(catalogue, newNode(spec, "probe", { x: 0, y: 0 }), port.produces)[0];
    return first !== undefined && first.produces.some((kind) => wanted.includes(kind));
  });
}

// --- Edits. Each returns a new flow and never touches the one it was given. ---

const RESERVED = new Set(["unknown", "error", "main"]);

export function uniqueId(base: string, taken: Iterable<string>): string {
  const used = new Set(taken);
  const clean =
    base
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "_")
      .replace(/^_+|_+$/g, "")
      .slice(0, 40) || "passo";
  if (!used.has(clean) && !RESERVED.has(clean) && !/^(con|prn|aux|nul|com\d|lpt\d)$/.test(clean)) return clean;
  for (let n = 2; ; n += 1) {
    if (!used.has(`${clean}_${n}`)) return `${clean}_${n}`;
  }
}

export function newNode(spec: StepSpec, id: string, position: Position): FlowNode {
  const params: Params = {};
  for (const param of spec.params) {
    if (param.default === null) continue;
    params[param.name] = structuredClone(param.default);
  }
  // A question needs two answers at least; empty ones ask to be filled in.
  if (spec.outputs.mode === "dynamic_choices") {
    params[spec.outputs.param] = [
      { id: "resposta_1", label: "Sim" },
      { id: "resposta_2", label: "Não" },
    ];
  }
  return { id, kind: spec.kind, params, position, onError: "stop", retries: 0, keep: false };
}

export interface Added {
  flow: Flow;
  id: string;
}

export function isFull(flow: Flow): boolean {
  return flow.nodes.length >= MAX_NODES;
}

/** Put a step on its own, at `position` or in the first free place near it. */
export function addStep(catalogue: Catalogue, flow: Flow, spec: StepSpec, position: Position): Added {
  const id = uniqueId(spec.kind.split(".")[1] ?? spec.kind, flow.nodes.map((n) => n.id));
  const node = newNode(spec, id, position);
  node.position = freeSpot(catalogue, flow.nodes, node);
  return { flow: { ...flow, nodes: [...flow.nodes, node] }, id };
}

/** Put a step right after an output and connect it. */
export function addStepAfter(
  catalogue: Catalogue,
  flow: Flow,
  spec: StepSpec,
  from: string,
  output: string,
): Added {
  const source = flow.nodes.find((n) => n.id === from);
  if (!source) return addStep(catalogue, flow, spec, { x: 0, y: 0 });
  const ports = portsOf(catalogue, flow, from);
  const index = Math.max(0, ports.findIndex((p) => p.id === output));
  // Branches fan out around the middle of the step they leave.
  const spread = (index - (ports.length - 1) / 2) * (nodeHeight(catalogue, source) + 24);
  const added = addStep(catalogue, flow, spec, {
    x: source.position.x + NODE_WIDTH + GAP_X,
    y: source.position.y + (ports.length > 1 ? spread : 0),
  });
  return {
    id: added.id,
    flow: { ...added.flow, edges: [...flow.edges, { from, output, to: added.id }] },
  };
}

/** Put a step in the middle of a connection, moving what comes after it aside. */
export function insertStep(catalogue: Catalogue, flow: Flow, spec: StepSpec, edge: FlowEdge): Added {
  const source = flow.nodes.find((n) => n.id === edge.from);
  const target = flow.nodes.find((n) => n.id === edge.to);
  if (!source || !target) return addStepAfter(catalogue, flow, spec, edge.from, edge.output);
  const x = source.position.x + NODE_WIDTH + GAP_X;
  const push = Math.max(0, x + NODE_WIDTH + GAP_X - target.position.x);
  const later = downstream(flow.edges, edge.to).add(edge.to);
  const nodes = flow.nodes.map((node) =>
    push > 0 && later.has(node.id)
      ? { ...node, position: { x: node.position.x + push, y: node.position.y } }
      : node,
  );
  const added = addStep(catalogue, { ...flow, nodes }, spec, { x, y: target.position.y });
  const node = added.flow.nodes.at(-1)!;
  const output = outputPorts(catalogue, node)[0]?.id ?? "main";
  return {
    id: added.id,
    flow: {
      ...added.flow,
      // Same place in the list: the order of the lines is the order files join.
      edges: flow.edges.flatMap((e) =>
        sameEdge(e, edge)
          ? [
              { from: edge.from, output: edge.output, to: added.id },
              { from: added.id, output, to: edge.to },
            ]
          : [e],
      ),
    },
  };
}

export function sameEdge(a: FlowEdge, b: FlowEdge): boolean {
  return a.from === b.from && a.output === b.output && a.to === b.to;
}

export function connect(flow: Flow, edge: FlowEdge): Flow {
  const { from, output, to } = edge;
  return { ...flow, edges: [...flow.edges, { from, output, to }] };
}

export function disconnect(flow: Flow, edges: readonly FlowEdge[]): Flow {
  return { ...flow, edges: flow.edges.filter((e) => !edges.some((gone) => sameEdge(e, gone))) };
}

/**
 * Take steps away. When one had a single way in and led on, its neighbours are
 * joined, if they can be: removing a middle step should not cut the flow.
 */
export function removeSteps(catalogue: Catalogue, flow: Flow, ids: readonly string[]): Flow {
  let next = flow;
  for (const id of ids) {
    const before = next.edges.filter((e) => e.to === id);
    const after = next.edges.filter((e) => e.from === id && e.output !== ERROR_OUTPUT);
    next = {
      ...next,
      nodes: next.nodes.filter((n) => n.id !== id),
      edges: next.edges.filter((e) => e.from !== id && e.to !== id),
    };
    const outputs = new Set(after.map((e) => e.output));
    if (before.length !== 1 || outputs.size !== 1) continue;
    for (const { to } of after) {
      const joined = { from: before[0].from, output: before[0].output, to };
      if (refuseConnection(catalogue, next, joined) === null) next = connect(next, joined);
    }
  }
  return next;
}

export function moveSteps(flow: Flow, positions: ReadonlyMap<string, Position>): Flow {
  return {
    ...flow,
    nodes: flow.nodes.map((node) => {
      const position = positions.get(node.id);
      return position ? { ...node, position: { x: Math.round(position.x), y: Math.round(position.y) } } : node;
    }),
  };
}

export type NodePatch = Partial<Pick<FlowNode, "name" | "onError" | "retries" | "keep">>;

export function patchStep(flow: Flow, id: string, patch: NodePatch): Flow {
  const nodes = flow.nodes.map((node) => {
    if (node.id !== id) return node;
    const next = { ...node, ...patch };
    if (!next.name?.trim()) delete next.name;
    return next;
  });
  // The error way out only exists while the step uses it.
  const edges =
    patch.onError && patch.onError !== "branch"
      ? flow.edges.filter((e) => !(e.from === id && e.output === ERROR_OUTPUT))
      : flow.edges;
  return { ...flow, nodes, edges };
}

export function setParam(catalogue: Catalogue, flow: Flow, id: string, name: string, value: unknown): Flow {
  const node = flow.nodes.find((n) => n.id === id);
  if (!node) return flow;
  const params = { ...node.params };
  if (value === null) delete params[name];
  else params[name] = value;
  if (node.kind === "logic.if" && name === "field") {
    params.op = ifOperators(String(value))[0];
    params.value = value === "type" ? "pdf" : "";
  }
  const nodes = flow.nodes.map((n) => (n.id === id ? { ...n, params } : n));
  const outputs = catalogue.get(node.kind)?.outputs;
  // An answer taken away takes its lines with it.
  const gone =
    outputs?.mode === "dynamic_choices" && outputs.param === name
      ? choicesOf(node.params, name)
          .map((c) => c.id)
          .filter((old) => !choicesOf(params, name).some((c) => c.id === old))
      : [];
  const edges = gone.length > 0 ? flow.edges.filter((e) => e.from !== id || !gone.includes(e.output)) : flow.edges;
  return { ...flow, nodes, edges };
}

/** The comparisons that make sense for what "Se" looks at. */
export function ifOperators(field: string): string[] {
  if (field === "type") return ["equals", "not_equals"];
  if (field === "pages" || field === "size") return ["gt", "gte", "lt", "lte", "equals", "not_equals"];
  return ["contains", "not_contains", "starts_with", "ends_with", "equals", "not_equals"];
}

export interface Clip {
  nodes: FlowNode[];
  edges: FlowEdge[];
}

/** Copy steps and the lines between them. A flow has one start, so that stays. */
export function copySteps(catalogue: Catalogue, flow: Flow, ids: ReadonlySet<string>): Clip {
  const nodes = flow.nodes.filter((n) => ids.has(n.id) && !isTrigger(catalogue, n));
  const kept = new Set(nodes.map((n) => n.id));
  return { nodes, edges: flow.edges.filter((e) => kept.has(e.from) && kept.has(e.to)) };
}

export function pasteSteps(flow: Flow, clip: Clip, offset = 40): { flow: Flow; ids: string[] } {
  const room = Math.max(0, MAX_NODES - flow.nodes.length);
  const source = clip.nodes.slice(0, room);
  const taken = new Set(flow.nodes.map((n) => n.id));
  const renamed = new Map<string, string>();
  for (const node of source) {
    const id = uniqueId(node.id.replace(/_\d+$/, ""), taken);
    taken.add(id);
    renamed.set(node.id, id);
  }
  const nodes = source.map((node) => ({
    ...node,
    id: renamed.get(node.id)!,
    params: renameSteps(node.params, renamed),
    position: { x: node.position.x + offset, y: node.position.y + offset },
  }));
  const edges = clip.edges
    .filter((e) => renamed.has(e.from) && renamed.has(e.to))
    .map((e) => ({ ...e, from: renamed.get(e.from)!, to: renamed.get(e.to)! }));
  return {
    flow: { ...flow, nodes: [...flow.nodes, ...nodes], edges: [...flow.edges, ...edges] },
    ids: nodes.map((n) => n.id),
  };
}

/** "Resposta de <passo>" follows the step it was copied with. */
function renameSteps(params: Params, renamed: ReadonlyMap<string, string>): Params {
  return Object.fromEntries(
    Object.entries(params).map(([name, value]) => [
      name,
      typeof value === "string"
        ? value.replace(/\{\{step\.([\w-]+)\}\}/g, (whole, id: string) =>
            renamed.has(id) ? `{{step.${renamed.get(id)}}}` : whole,
          )
        : structuredClone(value),
    ]),
  );
}

/**
 * Steps in the order they run, the start first. Steps in a loop, which only a
 * hand-written flow has, come last in the order they were written.
 */
export function readingOrder(catalogue: Catalogue, flow: Flow): FlowNode[] {
  const waiting = new Map(flow.nodes.map((n) => [n.id, 0]));
  for (const edge of flow.edges) {
    if (waiting.has(edge.from) && waiting.has(edge.to)) waiting.set(edge.to, waiting.get(edge.to)! + 1);
  }
  const byId = new Map(flow.nodes.map((n) => [n.id, n]));
  const loose = flow.nodes.filter((n) => waiting.get(n.id) === 0);
  // Steps nothing leads to are read after the flow itself.
  const stack = [
    ...loose.filter((n) => !isTrigger(catalogue, n)).reverse(),
    ...loose.filter((n) => isTrigger(catalogue, n)).reverse(),
  ];
  const order: FlowNode[] = [];
  const seen = new Set<string>();
  while (stack.length > 0) {
    const node = stack.pop()!;
    if (seen.has(node.id)) continue;
    seen.add(node.id);
    order.push(node);
    // A branch is read to its end before the next one starts.
    const ports = outputPorts(catalogue, node).map((p) => p.id);
    const next = flow.edges
      .filter((e) => e.from === node.id && byId.has(e.to))
      .sort((a, b) => ports.indexOf(b.output) - ports.indexOf(a.output));
    for (const edge of next) {
      const left = waiting.get(edge.to)! - 1;
      waiting.set(edge.to, left);
      if (left === 0) stack.push(byId.get(edge.to)!);
    }
  }
  return [...order, ...flow.nodes.filter((n) => !seen.has(n.id))];
}

export function emptyFlow(catalogue: Catalogue, id: string, name: string, triggerKind = "trigger.manual"): Flow {
  const spec = catalogue.get(triggerKind);
  return {
    v: 1,
    id,
    name,
    enabled: false,
    createdBy: "user",
    nodes: spec ? [newNode(spec, "inicio", { x: 0, y: 0 })] : [],
    edges: [],
  };
}

/**
 * Where a step picked from the list goes: after the selected step, else after
 * the last loose end that fits, else nowhere in particular.
 */
export function bestSource(
  catalogue: Catalogue,
  flow: Flow,
  spec: StepSpec,
  selected?: string,
): { from: string; output: string } | null {
  const order = readingOrder(catalogue, flow).map((n) => n.id);
  const free = (id: string) =>
    portsOf(catalogue, flow, id).filter(
      (p) =>
        !p.isError &&
        !flow.edges.some((e) => e.from === id && e.output === p.id) &&
        p.produces.some((kind) => spec.input.accepts.includes(kind)),
    );
  if (selected) {
    const port =
      free(selected)[0] ??
      portsOf(catalogue, flow, selected).find((p) => p.produces.some((kind) => spec.input.accepts.includes(kind)));
    if (port) return { from: selected, output: port.id };
  }
  for (const id of order.reverse()) {
    const port = free(id)[0];
    if (port) return { from: id, output: port.id };
  }
  return null;
}

/** A flow starts in one way: a new start takes the place of the old one. */
export function setStart(catalogue: Catalogue, flow: Flow, spec: StepSpec): Added {
  const old = flow.nodes.find((n) => isTrigger(catalogue, n));
  if (!old) {
    const left = Math.min(0, ...flow.nodes.map((n) => n.position.x - NODE_WIDTH - GAP_X));
    return addStep(catalogue, flow, spec, { x: left, y: flow.nodes[0]?.position.y ?? 0 });
  }
  const next = newNode(spec, old.id, old.position);
  return { flow: { ...flow, nodes: flow.nodes.map((n) => (n === old ? next : n)) }, id: old.id };
}

/** Steps whose answer can be used in the text of `id`, in the order they run. */
export function answersBefore(catalogue: Catalogue, flow: Flow, id: string): FlowNode[] {
  const before = upstream(flow.edges, id);
  return readingOrder(catalogue, flow).filter((n) => n.id !== id && before.has(n.id) && catalogue.get(n.kind)?.isAi);
}
