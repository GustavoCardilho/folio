import { lazy, Suspense, useEffect, useRef } from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  blur,
  ReducedMotionConfig,
  transition,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";

import { SidebarInset, SidebarProvider, SidebarTrigger } from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { AgentsPage } from "@/agents/AgentsPage";
import { DefaultAgentSync } from "@/agents/DefaultAgentSync";
import { ChatProvider } from "@/folio/chat";
import { FolioFeed } from "@/folio/FolioFeed";
import { FolioProvider, useFolio } from "@/folio/folio";
import { LiveEventsProvider } from "@/folio/live";
import { MascotButton } from "@/folio/MascotButton";
import { FlowsProvider } from "@/flows/flows";
import { FlowsPage } from "@/flows/FlowsPage";
import { HomePage } from "@/pages/HomePage";
import { IntegrationsPage } from "@/pages/IntegrationsPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { PanelProvider, usePanelHost } from "@/panel/panel";
import { SidePanel } from "@/panel/SidePanel";
import { PreferencesProvider } from "@/settings/preferences";
import { ComingSoonPage } from "@/tools/coming-soon/ComingSoonPage";
import { ReaderProvider } from "@/tools/markdown-reader/reader";
import { MergerProvider } from "@/tools/merge-pdf/merger";
import { PdfReaderProvider } from "@/tools/pdf-reader/reader";
import { ConverterProvider } from "@/tools/pdf-to-markdown/converter";
import { findTool } from "@/tools/registry";
import { AppSidebar } from "./AppSidebar";
import { ConfigProvider } from "./config";
import { NavigationProvider, useNavigation, type ViewId } from "./navigation";

/** The canvas and its libraries are only loaded by who opens a flow. */
const FlowEditorPage = lazy(() => import("@/flows/editor/FlowEditorPage"));

function ViewContent({ view }: { view: ViewId }) {
  if (view === "home") return <HomePage />;
  if (view === "settings") return <SettingsPage />;
  if (view === "integrations") return <IntegrationsPage />;
  if (view === "flows") return <FlowsPage />;
  if (view.startsWith("flow:")) {
    return (
      <Suspense fallback={<div className="h-svh" aria-busy="true" />}>
        <FlowEditorPage id={view.slice("flow:".length)} />
      </Suspense>
    );
  }
  if (view === "agents" || view === "agents:triggers") return <AgentsPage />;
  const tool = findTool(view.slice("tool:".length));
  if (!tool) return <HomePage />;
  if (tool.status === "soon" || !tool.Page) return <ComingSoonPage tool={tool} />;
  return <tool.Page />;
}

/** Swaps pages like tab panels: the old one blurs out, then the new one fades in. */
function AnimatedView() {
  const { view } = useNavigation();
  const panelOut = useTempoTransition(transition.panelOut);
  const panelIn = useTempoTransition(transition.panelIn);
  return (
    <AnimatePresence mode="wait" initial={false}>
      <motion.div
        // The two tabs of Agentes de IA are one page.
        key={view === "agents:triggers" ? "agents" : view}
        className="min-h-full"
        initial={{ opacity: 0, filter: blur.panel }}
        animate={{ opacity: 1, filter: "blur(0px)", transition: panelIn }}
        exit={{ opacity: 0, filter: blur.panel, transition: panelOut }}
      >
        <ViewContent view={view} />
      </motion.div>
    </AnimatePresence>
  );
}

function Shell() {
  const { view } = useNavigation();
  const { sidebarOpen, setSidebarOpen } = usePanelHost();
  const { dismissPageOffers } = useFolio();

  // What Folio offered about one page means nothing on the next.
  const lastView = useRef(view);
  useEffect(() => {
    if (lastView.current === view) return;
    lastView.current = view;
    dismissPageOffers();
  }, [dismissPageOffers, view]);

  return (
    <SidebarProvider open={sidebarOpen} onOpenChange={setSidebarOpen}>
      <AppSidebar />
      <SidebarInset className="relative h-svh overflow-hidden">
        <SidePanel>
          <div className="relative h-full overflow-hidden">
            <SidebarTrigger className="absolute top-3 left-3 z-20 text-muted-foreground" />
            {/* Scrolling to a control stops short of the mascot. */}
            <div className="h-full scroll-pb-24 overflow-y-auto">
              <AnimatedView />
            </div>
            <FolioFeed variant="floating" />
            <MascotButton />
          </div>
        </SidePanel>
      </SidebarInset>
    </SidebarProvider>
  );
}

export function App() {
  return (
    <ReducedMotionConfig>
      <PreferencesProvider>
        <FolioProvider>
          <ConfigProvider>
            <NavigationProvider>
              <PanelProvider>
                <ReaderProvider>
                  <PdfReaderProvider>
                    <MergerProvider>
                      <ConverterProvider>
                        <ChatProvider>
                          <DefaultAgentSync />
                          <LiveEventsProvider>
                            <FlowsProvider>
                              <TooltipProvider delayDuration={300}>
                                <Shell />
                              </TooltipProvider>
                            </FlowsProvider>
                          </LiveEventsProvider>
                        </ChatProvider>
                      </ConverterProvider>
                    </MergerProvider>
                  </PdfReaderProvider>
                </ReaderProvider>
              </PanelProvider>
            </NavigationProvider>
          </ConfigProvider>
        </FolioProvider>
      </PreferencesProvider>
    </ReducedMotionConfig>
  );
}
