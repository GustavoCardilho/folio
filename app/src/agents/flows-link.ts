import type { NavigationValue } from "@/app/navigation";

/**
 * The one place that connects this page and `show flows` to the page Fluxos.
 * To connect it: set `FLOWS_PAGE_READY` to true and make `openFlowsPage` call
 * `navigate(flowId ? flowView(flowId) : "flows")`.
 */
export const FLOWS_PAGE_READY: boolean = false;

/** Open Fluxos, or one flow in its editor. */
export function openFlowsPage(_navigate: NavigationValue["navigate"], _flowId?: string): void {}
