import { memo } from "react";
import { BaseEdge, EdgeLabelRenderer, getBezierPath, type Edge, type EdgeProps } from "@xyflow/react";
import { Plus, X } from "lucide-react";

import { cn } from "@/lib/utils";
import { disconnect } from "../graph";
import { edgeCount } from "../runs";
import type { FlowEdge } from "../types";
import { besideElement, useEditor } from "./context";

export type StepRfEdge = Edge<{ edge: FlowEdge; near: boolean }, "step">;

const BUTTON =
  "pointer-events-auto grid size-6 place-items-center rounded-full border bg-popover text-muted-foreground shadow-sm transition-colors outline-none hover:border-primary hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50";

export const StepEdge = memo(function StepEdge(props: EdgeProps<StepRfEdge>) {
  const { run, openAdd, edit, stepTitle } = useEditor();
  const [path, x, y] = getBezierPath({ ...props, sourceX: props.sourceX - 12, curvature: 0.35 });
  const edge = props.data?.edge;
  if (!edge) return null;
  const count = run ? edgeCount(run.record, edge) : null;
  const target = run?.record.steps[edge.to]?.status;
  const flowing = target === "running" && (count ?? 0) > 0;
  const between = `${stepTitle(edge.from) ?? ""} e ${stepTitle(edge.to) ?? ""}`;
  return (
    <>
      <BaseEdge
        path={path}
        interactionWidth={24}
        className={cn(
          "flow-line",
          props.selected && "flow-line-selected",
          edge.output === "error" && "flow-line-error",
          run && (count === null ? "flow-line-idle" : count > 0 ? "flow-line-done" : "flow-line-idle"),
          flowing && "flow-line-flowing",
        )}
      />
      <EdgeLabelRenderer>
        <div
          className={cn("flow-line-tools nodrag nopan pointer-events-none absolute flex gap-1", (props.selected || props.data?.near) && "flow-line-tools-shown")}
          style={{ transform: `translate(-50%, -50%) translate(${x}px, ${y}px)` }}
          data-edge={props.id}
        >
          {run ? (
            count !== null && count > 0 ? (
              <span
                className="rounded-full border border-success-border bg-success-surface px-2 py-0.5 text-xs font-semibold text-success-foreground tabular-nums"
                aria-label={`${count} ${count === 1 ? "item passou" : "itens passaram"} entre ${between}`}
              >
                {count}
              </span>
            ) : null
          ) : (
            <>
              <button
                type="button"
                tabIndex={props.selected ? 0 : -1}
                className={BUTTON}
                aria-label={`Adicionar passo entre ${between}`}
                title="Adicionar passo aqui"
                onClick={(e) =>
                  openAdd({ from: edge.from, output: edge.output, before: edge.to, at: besideElement(e.currentTarget) })
                }
              >
                <Plus className="size-3.5" />
              </button>
              <button
                type="button"
                tabIndex={props.selected ? 0 : -1}
                className={BUTTON}
                aria-label={`Desligar ${between}`}
                title="Desfazer a ligação"
                onClick={() => edit((flow) => disconnect(flow, [edge]))}
              >
                <X className="size-3.5" />
              </button>
            </>
          )}
        </div>
      </EdgeLabelRenderer>
    </>
  );
});
