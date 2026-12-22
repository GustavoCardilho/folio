import { memo } from "react";

import { cn } from "@/lib/utils";
import { flowBounds, nodeHeight, NODE_WIDTH } from "./geometry";
import type { Catalogue } from "./graph";
import { groupHue } from "./look";
import type { Flow } from "./types";

/** The drawing of a flow, small: its shape and the color of each step. */
export const Miniature = memo(function Miniature({
  flow,
  catalogue,
  className,
}: {
  flow: Flow;
  catalogue: Catalogue;
  className?: string;
}) {
  const bounds = flowBounds(catalogue, flow.nodes);
  const pad = 40;
  const nodes = new Map(flow.nodes.map((n) => [n.id, n]));
  return (
    <svg
      aria-hidden="true"
      viewBox={`${bounds.x - pad} ${bounds.y - pad} ${bounds.width + pad * 2} ${Math.max(bounds.height, 200) + pad * 2}`}
      preserveAspectRatio="xMidYMid meet"
      className={cn("h-24 w-full", className)}
    >
      {flow.edges.map((edge, i) => {
        const [a, b] = [nodes.get(edge.from), nodes.get(edge.to)];
        if (!a || !b) return null;
        const x1 = a.position.x + NODE_WIDTH;
        const y1 = a.position.y + nodeHeight(catalogue, a) / 2;
        const y2 = b.position.y + nodeHeight(catalogue, b) / 2;
        const bend = Math.max(30, (b.position.x - x1) / 2);
        return (
          <path
            key={i}
            d={`M${x1} ${y1} C${x1 + bend} ${y1} ${b.position.x - bend} ${y2} ${b.position.x} ${y2}`}
            className="fill-none stroke-muted-foreground/45"
            strokeWidth={7}
          />
        );
      })}
      {flow.nodes.map((node) => (
        <g key={node.id} className={groupHue(catalogue.get(node.kind)?.group)}>
          <rect
            x={node.position.x}
            y={node.position.y}
            width={NODE_WIDTH}
            height={nodeHeight(catalogue, node)}
            rx={24}
            className="fill-card stroke-border"
            strokeWidth={6}
          />
          <rect x={node.position.x + 24} y={node.position.y + 24} width={44} height={44} rx={12} fill="var(--hue)" />
          <rect x={node.position.x + 86} y={node.position.y + 37} width={112} height={18} rx={9} className="fill-muted-foreground/30" />
        </g>
      ))}
    </svg>
  );
});
