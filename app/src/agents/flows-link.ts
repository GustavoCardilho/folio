import { useNavigation } from "@/app/navigation";
import { useOpenFlow } from "@/flows/open-flow";

export interface FlowsLink {
  /** Open one flow in the editor. */
  openFlow: (id: string) => void;
  /** Open the page Fluxos. */
  openList: () => void;
}

/** The one place that connects the rules to the page Fluxos. */
export function useFlowsLink(): FlowsLink | null {
  const { navigate } = useNavigation();
  const openFlow = useOpenFlow();
  return { openFlow, openList: () => navigate("flows") };
}
