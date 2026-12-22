import "@xyflow/react/dist/base.css";

import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import {
  Background,
  BackgroundVariant,
  MiniMap,
  ReactFlow,
  ReactFlowProvider,
  SelectionMode,
  useReactFlow,
  useViewport,
  type AriaLabelConfig,
  type EdgeChangeset,
  type NodeChangeset,
} from "@xyflow/react";
import { Maximize, Minus, Plus } from "lucide-react";
import { useShouldReduceMotion } from "@animate-ui/react/utils/motion";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { NODE_WIDTH, nodeHeight } from "../geometry";
import { moveSteps, refuseConnection } from "../graph";
import { groupHue } from "../look";
import type { Position } from "../types";
import { edgeKey, useEditor } from "./context";
import { StepEdge, type StepRfEdge } from "./StepEdge";
import { StepNode, type StepRfNode } from "./StepNode";

const nodeTypes = { step: StepNode };
const edgeTypes = { step: StepEdge };
const MIN_ZOOM = 0.15;
const MAX_ZOOM = 1.6;
const DIRECTIONS: Record<string, string> = { up: "para cima", down: "para baixo", left: "para a esquerda", right: "para a direita" };

const ARIA: Partial<AriaLabelConfig> = {
  "node.a11yDescription.default":
    "Aperte Enter para escolher o passo. Depois, use as setas para mover, Delete para apagar e Esc para soltar.",
  "node.a11yDescription.keyboardDisabled": "Aperte Enter para escolher o passo.",
  "node.a11yDescription.ariaLiveMessage": ({ direction }) => `Passo movido ${DIRECTIONS[direction] ?? ""}`,
  "controls.ariaLabel": "Zoom",
  "controls.zoomIn.ariaLabel": "Aproximar",
  "controls.zoomOut.ariaLabel": "Afastar",
  "controls.fitView.ariaLabel": "Ver o fluxo todo",
  "minimap.ariaLabel": "Mapa do fluxo",
  "handle.ariaLabel": "Ponto de ligação",
};

export interface CanvasHandle {
  /** The place on the canvas under a point of the screen, or `null` outside it. */
  placeAt: (x: number, y: number) => Position | null;
  center: () => Position;
  fit: () => void;
  /** Bring a step, and `room` under it, into view without changing the zoom. */
  reveal: (id: string, room?: { width: number; height: number }) => void;
}

function ZoomBar({ onFit }: { onFit: () => void }) {
  const { zoomIn, zoomOut } = useReactFlow();
  const { zoom } = useViewport();
  return (
    <div role="group" aria-label="Zoom" className="flex items-center rounded-lg border bg-popover p-0.5 shadow-sm">
      <Button size="icon-sm" variant="ghost" aria-label="Afastar" disabled={zoom <= MIN_ZOOM} onClick={() => void zoomOut()}>
        <Minus />
      </Button>
      <span className="w-10 text-center text-xs text-muted-foreground tabular-nums">{Math.round(zoom * 100)}%</span>
      <Button size="icon-sm" variant="ghost" aria-label="Aproximar" disabled={zoom >= MAX_ZOOM} onClick={() => void zoomIn()}>
        <Plus />
      </Button>
      <Button size="icon-sm" variant="ghost" aria-label="Ver o fluxo todo" title="Ver o fluxo todo" onClick={onFit}>
        <Maximize />
      </Button>
    </div>
  );
}

function Inner({ ref, showMap }: { ref?: Ref<CanvasHandle>; showMap: boolean }) {
  const editor = useEditor();
  const { catalogue, flow, kinds, edit, selected, select, selectedEdge, selectEdge, openAdd, connect, run, stepTitle } = editor;
  const api = useReactFlow<StepRfNode, StepRfEdge>();
  const reduce = useShouldReduceMotion();
  const box = useRef<HTMLDivElement>(null);
  const [nodes, setNodes] = useState<StepRfNode[]>([]);
  const [connecting, setConnecting] = useState(false);
  const [near, setNear] = useState<string | null>(null);
  const nearTimer = useRef<number | undefined>(undefined);
  const locked = run !== null;
  const duration = reduce ? 0 : 250;

  // The flow is the truth; React Flow also keeps sizes, and places while dragging.
  useLayoutEffect(() => {
    setNodes((old) => {
      const known = new Map(old.map((n) => [n.id, n]));
      return flow.nodes.map((node) => ({
        ...known.get(node.id),
        id: node.id,
        type: "step" as const,
        position: node.position,
        data: known.get(node.id)?.data ?? {},
        selected: selected.has(node.id),
        ariaLabel: stepTitle(node.id),
        deletable: false,
      }));
    });
  }, [flow.nodes, selected, stepTitle]);

  const edges = useMemo<StepRfEdge[]>(
    () =>
      flow.edges.map((edge) => {
        const id = edgeKey(edge);
        return {
          id,
          type: "step",
          source: edge.from,
          sourceHandle: edge.output,
          target: edge.to,
          selected: id === selectedEdge,
          focusable: false,
          deletable: false,
          data: { edge, near: id === near },
        };
      }),
    [flow.edges, near, selectedEdge],
  );

  const onNodesChange = useCallback(
    (changes: NodeChangeset<StepRfNode>) => {
      setNodes((old) => changes.applyTo(old));
      const picks = changes.getByType("select");
      if (picks.length > 0) {
        const next = new Set(selected);
        for (const pick of picks) {
          if (pick.selected) next.add(pick.id);
          else next.delete(pick.id);
        }
        select(next);
      }
      // Arrow keys move without dragging; drags are kept when they end.
      const steps = changes
        .getByType("position")
        .flatMap((c) => (c.position && !c.dragging ? [[c.id, c.position] as const] : []));
      if (steps.length > 0 && !locked) edit((f) => moveSteps(f, new Map(steps)), "move");
    },
    [edit, locked, select, selected],
  );

  const onEdgesChange = useCallback(
    (changes: EdgeChangeset<StepRfEdge>) => {
      for (const change of changes.getByType("select")) {
        if (change.selected) selectEdge(change.id);
        else if (change.id === selectedEdge) selectEdge(null);
      }
    },
    [selectEdge, selectedEdge],
  );

  const fit = useCallback(
    (instant = false) => void api.fitView({ padding: "28px", maxZoom: 1, duration: instant ? 0 : duration }),
    [api, duration],
  );

  useImperativeHandle(ref, () => ({
    placeAt: (x, y) => {
      const at = box.current?.getBoundingClientRect();
      if (!at || x < at.left || x > at.right || y < at.top || y > at.bottom) return null;
      return api.screenToFlowPosition({ x, y });
    },
    center: () => {
      const at = box.current!.getBoundingClientRect();
      const middle = api.screenToFlowPosition({ x: at.left + at.width / 2, y: at.top + at.height / 2 });
      return { x: middle.x - NODE_WIDTH / 2, y: middle.y - 46 };
    },
    fit: () => fit(),
    reveal: (id, room = { width: 0, height: 0 }) => {
      const node = flow.nodes.find((n) => n.id === id);
      const at = box.current;
      if (!node || !at) return;
      const { x, y, zoom } = api.getViewport();
      const margin = 32;
      const middle = (node.position.x + NODE_WIDTH / 2) * zoom + x;
      const left = Math.min(node.position.x * zoom + x, middle - room.width / 2);
      const top = node.position.y * zoom + y;
      const right = Math.max((node.position.x + NODE_WIDTH + 30) * zoom + x, middle + room.width / 2);
      const bottom = top + nodeHeight(catalogue, node) * zoom + room.height;
      const push = (start: number, end: number, size: number) =>
        end > size - margin ? size - margin - end : start < margin ? margin - start : 0;
      const dx = push(left, right, at.clientWidth);
      const dy = push(top, bottom, at.clientHeight);
      if (dx !== 0 || dy !== 0) void api.setViewport({ x: x + dx, y: y + dy, zoom }, { duration });
    },
  }));

  // The first view waits for the cards to be measured, or it would be empty.
  const fitted = useRef(false);
  const measured = nodes.length > 0 && nodes.every((n) => n.measured?.width);
  useEffect(() => {
    if (!measured || fitted.current) return;
    fitted.current = true;
    fit(true);
  }, [fit, measured]);

  return (
    <div ref={box} className={cn("flow-canvas relative h-full min-w-0 flex-1", connecting && "flow-connecting")} data-testid="flow-canvas">
      <ReactFlow<StepRfNode, StepRfEdge>
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        nodesDraggable={!locked}
        nodesConnectable={!locked}
        elementsSelectable
        minZoom={MIN_ZOOM}
        maxZoom={MAX_ZOOM}
        deleteKeyCode={null}
        selectionKeyCode="Shift"
        multiSelectionKeyCode={["Control", "Meta", "Shift"]}
        selectionMode={SelectionMode.Partial}
        nodeDragThreshold={3}
        connectionDragThreshold={6}
        connectionRadius={36}
        connectOnClick={false}
        ariaLabelConfig={ARIA}
        proOptions={{ hideAttribution: true }}
        isValidConnection={(c) =>
          refuseConnection(catalogue, flow, { from: c.source, output: c.sourceHandle ?? "", to: c.target }) === null
        }
        onConnectStart={() => setConnecting(true)}
        onConnect={(c) => connect({ from: c.source, output: c.sourceHandle ?? "", to: c.target })}
        onConnectEnd={(event, state) => {
          setConnecting(false);
          const from = state.fromNode?.id;
          const output = state.fromHandle?.id;
          if (!from || !output || state.isValid) return;
          // `connect` says why this one cannot be.
          if (state.toNode) return connect({ from, output, to: state.toNode.id });
          const point = "changedTouches" in event ? event.changedTouches[0] : event;
          const place = api.screenToFlowPosition({ x: point.clientX, y: point.clientY });
          openAdd({
            from,
            output,
            at: { x: point.clientX, y: point.clientY },
            position: { x: place.x, y: place.y - 46 },
          });
        }}
        onEdgeMouseEnter={(_, edge) => {
          window.clearTimeout(nearTimer.current);
          setNear(edge.id);
        }}
        onEdgeMouseLeave={() => {
          nearTimer.current = window.setTimeout(() => setNear(null), 450);
        }}
        onPaneClick={() => {
          select([]);
          selectEdge(null);
        }}
      >
        <Background variant={BackgroundVariant.Dots} gap={22} size={1.4} color="color-mix(in oklch, var(--muted-foreground) 28%, transparent)" />
        {showMap ? (
          <MiniMap<StepRfNode>
            position="bottom-left"
            pannable
            zoomable
            className="mb-13! overflow-hidden rounded-lg border bg-popover shadow-sm"
            style={{ width: 168, height: 104 }}
            bgColor="var(--popover)"
            maskColor="color-mix(in oklch, var(--muted) 70%, transparent)"
            nodeBorderRadius={12}
            nodeColor="var(--hue)"
            nodeClassName={(node) => groupHue(catalogue.get(flow.nodes.find((n) => n.id === node.id)?.kind ?? "")?.group)}
          />
        ) : null}
        <div className="absolute bottom-4 left-4 z-5">
          <ZoomBar onFit={() => fit()} />
        </div>
      </ReactFlow>
      <span className="sr-only">{`Desenho do fluxo com ${kinds.size} passos. A lista tem tudo o que o desenho tem.`}</span>
    </div>
  );
}

/** The flow drawn as cards and lines. Everything here also works in the list. */
export function Canvas(props: { ref?: Ref<CanvasHandle>; showMap: boolean }) {
  return (
    <ReactFlowProvider>
      <Inner {...props} />
    </ReactFlowProvider>
  );
}
