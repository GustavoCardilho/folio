import { Tabs } from "radix-ui";

import { useNavigation } from "@/app/navigation";
import { useFolio } from "@/folio/folio";
import { PageLayout } from "@/pages/PageLayout";
import { AgentsTab } from "./AgentsTab";
import { TriggersTab } from "./TriggersTab";
import { useRules } from "./use-rules";

const TAB =
  "-mb-px border-b-2 border-transparent px-1 pb-2.5 text-sm font-medium text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:rounded-sm focus-visible:ring-3 focus-visible:ring-ring/50 data-[state=active]:border-primary data-[state=active]:text-foreground";
const PANEL = "flex flex-col gap-10 pt-7 outline-none";

export function AgentsPage() {
  const { view, navigate } = useNavigation();
  const { playSound } = useFolio();
  // Above the tabs, so a test goes on while the user checks the other one.
  const rules = useRules();

  return (
    <PageLayout
      icon="🤖"
      title="Agentes de IA"
      description="A IA que você já usa, trabalhando com seus PDFs e notas. No chat ou sozinha, quando algo acontecer."
    >
      <Tabs.Root
        value={view === "agents:triggers" ? "triggers" : "agents"}
        onValueChange={(tab) => {
          playSound("click");
          navigate(tab === "triggers" ? "agents:triggers" : "agents");
        }}
      >
        <Tabs.List aria-label="Agentes de IA" className="flex gap-6 border-b">
          <Tabs.Trigger value="agents" className={TAB}>
            Agentes
          </Tabs.Trigger>
          <Tabs.Trigger value="triggers" className={TAB}>
            Gatilhos
          </Tabs.Trigger>
        </Tabs.List>
        <Tabs.Content value="agents" className={PANEL}>
          <AgentsTab />
        </Tabs.Content>
        <Tabs.Content value="triggers" className={PANEL}>
          <TriggersTab rules={rules} />
        </Tabs.Content>
      </Tabs.Root>
    </PageLayout>
  );
}
