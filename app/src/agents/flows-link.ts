export interface FlowsLink {
  /** Open one flow in the editor. */
  openFlow: (id: string) => void;
  /** Open the page Fluxos. */
  openList: () => void;
}

/**
 * The one place that connects the rules to the page Fluxos; while it returns
 * `null`, links to it are not shown. To connect it once that page is here:
 *
 *   const { navigate } = useNavigation();
 *   const openFlow = useOpenFlow(); // "@/flows/open-flow"
 *   return { openFlow, openList: () => navigate("flows") };
 */
export function useFlowsLink(): FlowsLink | null {
  return null;
}
