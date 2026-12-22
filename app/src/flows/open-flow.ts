import { flowView, useNavigation } from "@/app/navigation";

/** Open a flow in its editor from any page. Asks first when leaving would lose work. */
export function useOpenFlow(): (id: string) => void {
  const { navigate } = useNavigation();
  return (id) => navigate(flowView(id));
}
