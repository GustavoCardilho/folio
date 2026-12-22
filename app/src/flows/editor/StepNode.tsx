import { memo } from "react";
import { Handle, NodeToolbar, Position, type Node, type NodeProps } from "@xyflow/react";
import { Check, CircleAlert, Hand, KeyRound, LoaderCircle, Minus, Plus, X } from "lucide-react";

import { cn } from "@/lib/utils";
import { NODE_HEAD_HEIGHT, NODE_WIDTH, PORT_HEIGHT } from "../geometry";
import { outputPorts, type Port } from "../graph";
import { groupHue, stepIcon } from "../look";
import { PauseForm } from "../PauseForm";
import { TemplateText } from "../TemplateText";
import type { StepStatus } from "../types";
import { outputLabel, problemLine, STEP_STATUS_WORDS, stepTitle, stepWords } from "../wording";
import { besideElement, useEditor } from "./context";

export type StepRfNode = Node<Record<string, never>, "step">;

const RING: Partial<Record<StepStatus, string>> = {
  running: "border-primary ring-2 ring-primary/40",
  done: "border-success ring-1 ring-success/50",
  failed: "border-destructive ring-2 ring-destructive/40",
  needs_approval: "border-warning ring-2 ring-warning/50",
  needs_password: "border-warning ring-2 ring-warning/50",
  skipped: "opacity-55",
  waiting: "opacity-75",
  cancelled: "opacity-55",
};

/** `compact`: only the icon, for cards, where the border already has the color. */
export function StepStatusMark({
  status,
  progress,
  compact,
}: {
  status: StepStatus;
  progress?: { done: number; total: number };
  compact?: boolean;
}) {
  const base = cn(
    "inline-flex shrink-0 items-center gap-1 rounded-full py-0.5 text-[11px] leading-4 font-medium",
    compact && status !== "running" ? "px-1" : "px-1.5",
    compact && "h-5",
  );
  const words = STEP_STATUS_WORDS[status];
  const label = compact ? <span className="sr-only">{words}</span> : words;
  switch (status) {
    case "running":
      return (
        <span className={cn(base, "bg-primary/12 text-foreground tabular-nums")}>
          <LoaderCircle className="size-3 text-primary motion-safe:animate-spin" aria-hidden="true" />
          {progress && progress.total > 1 ? `${progress.done} de ${progress.total}` : label}
        </span>
      );
    case "done":
      return (
        <span className={cn(base, "bg-success-surface text-success-foreground")}>
          <Check className="size-3" aria-hidden="true" />
          {label}
        </span>
      );
    case "failed":
      return (
        <span className={cn(base, "bg-destructive/12 text-destructive")}>
          <X className="size-3" aria-hidden="true" />
          {label}
        </span>
      );
    case "needs_approval":
    case "needs_password": {
      const Icon = status === "needs_approval" ? Hand : KeyRound;
      return (
        <span className={cn(base, "bg-warning/20 text-foreground")}>
          <Icon className="size-3" aria-hidden="true" />
          {compact ? label : "Sua vez"}
        </span>
      );
    }
    default:
      return (
        <span className={cn(base, "bg-muted text-muted-foreground")}>
          <Minus className="size-3" aria-hidden="true" />
          {label}
        </span>
      );
  }
}

/**
 * A way out: click for the steps that fit, or drag a line to another step.
 * Free ones always show their "+"; used ones show it when the card is pointed at.
 */
function OutputHandle({ id, port, title, top, free }: { id: string; port: Port; title: string; top: string; free: boolean }) {
  const { openAdd, run, flow, stepTitle: titleOf } = useEditor();
  const add = (element: Element) => openAdd({ from: id, output: port.id, at: besideElement(element) });
  const locked = run !== null;
  const goesTo = flow.edges.filter((e) => e.from === id && e.output === port.id).map((e) => titleOf(e.to));
  return (
    <Handle
      type="source"
      position={Position.Right}
      id={port.id}
      isConnectable={!locked}
      style={{ top }}
      role="button"
      tabIndex={locked ? -1 : 0}
      data-testid={`flow-add-${id}-${port.id}`}
      aria-label={`Adicionar passo depois de ${title}${goesTo.length > 0 ? ` (já leva a ${goesTo.join(", ")})` : ""}`}
      onClick={(e) => {
        e.stopPropagation();
        if (!locked) add(e.currentTarget);
      }}
      onKeyDown={(e) => {
        if (locked || (e.key !== "Enter" && e.key !== " ")) return;
        e.preventDefault();
        e.stopPropagation();
        add(e.currentTarget);
      }}
      className={cn("flow-out", free && !locked && "flow-out-free", port.isError && "flow-out-error")}
    >
      <Plus className="pointer-events-none size-3.5" aria-hidden="true" />
    </Handle>
  );
}

export const StepNode = memo(function StepNode({ id, selected }: NodeProps<StepRfNode>) {
  const { catalogue, flow, kinds, problems, run, waiting, stepTitle: titleOf } = useEditor();
  const node = flow.nodes.find((n) => n.id === id);
  if (!node) return null;
  const spec = catalogue.get(node.kind);
  const words = stepWords(node.kind);
  const title = stepTitle(node);
  const Icon = stepIcon(node.kind);
  const ports = outputPorts(catalogue, node, kinds.get(id));
  const wrong = run ? [] : (problems.get(id) ?? []);
  const step = run?.record.steps[id];
  const status = step?.status;
  const asks = waiting.get(id);
  const used = (port: Port) => flow.edges.some((e) => e.from === id && e.output === port.id);

  return (
    <div
      data-testid={`flow-step-${id}`}
      data-status={status}
      className={cn(
        "flow-card group/step relative rounded-xl border bg-card text-left shadow-sm transition-[border-color,box-shadow,opacity]",
        groupHue(spec?.group),
        wrong.length > 0 && "border-warning",
        status && RING[status],
        status === "running" && "flow-pulse",
        selected && "border-primary ring-2 ring-ring/60",
      )}
      style={{ width: NODE_WIDTH }}
    >
      {spec?.group !== "trigger" ? (
        <>
          <span className="flow-in" aria-hidden="true" />
          <Handle type="target" position={Position.Left} isConnectableStart={false} isConnectable={!run} aria-hidden="true" className="flow-target" />
        </>
      ) : null}
      <div className="flex gap-2.5 overflow-hidden p-3" style={{ height: NODE_HEAD_HEIGHT - 2 }}>
        <span className="flow-tint grid size-8 shrink-0 place-items-center rounded-lg">
          <Icon className="size-4.5" aria-hidden="true" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-start gap-1.5">
            <span className="min-w-0 flex-1 truncate text-[13px] leading-5 font-semibold">{title}</span>
            {status ? <StepStatusMark compact status={status} progress={run?.progress[id]} /> : null}
            {wrong.length > 0 ? (
              <CircleAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
            ) : null}
          </div>
          <p className={cn("text-xs leading-[1.35] text-muted-foreground", wrong.length > 0 ? "line-clamp-2 text-foreground" : "line-clamp-3")}>
            {wrong.length > 0 ? (
              problemLine(wrong[0], node.kind)
            ) : (
              <TemplateText text={words.sentence(node.params)} stepTitle={titleOf} />
            )}
          </p>
        </div>
      </div>
      {ports.length > 1 ? (
        <div className="border-t pb-[7px]">
          {ports.map((port) => (
            <div
              key={port.id}
              className={cn("flex items-center justify-end pr-5 pl-3 text-xs", port.isError ? "text-destructive" : "text-foreground")}
              style={{ height: PORT_HEIGHT }}
            >
              <span className="truncate">{outputLabel(node, port)}</span>
            </div>
          ))}
        </div>
      ) : null}
      {ports.map((port, i) => (
        <OutputHandle
          key={port.id}
          id={id}
          port={port}
          free={!used(port)}
          title={ports.length > 1 ? `${title}, em “${outputLabel(node, port)}”` : title}
          top={ports.length > 1 ? `${NODE_HEAD_HEIGHT + PORT_HEIGHT * (i + 0.5)}px` : "50%"}
        />
      ))}
      {asks && !selected ? (
        <NodeToolbar isVisible position={Position.Bottom} offset={12} className="nodrag nopan nowheel">
          {/* Answering here is not choosing the step, which would move the form. */}
          <div onClick={(e) => e.stopPropagation()} className="w-72 rounded-xl border border-warning/60 bg-popover p-3.5 text-popover-foreground shadow-lg">
            <PauseForm request={asks.request} />
          </div>
        </NodeToolbar>
      ) : null}
    </div>
  );
});
