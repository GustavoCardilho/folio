import type { ToolDefinition } from "../types";

/** Placeholder: the friendly "coming soon" page for tools not built yet. */
export function ComingSoonPage({ tool }: { tool: ToolDefinition }) {
  return <div className="p-10 text-muted-foreground">{tool.name}: em breve</div>;
}
