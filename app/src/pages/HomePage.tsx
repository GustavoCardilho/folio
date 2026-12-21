import { motion } from "motion/react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { useMotionTokens, useShouldReduceMotion } from "@animate-ui/react/utils/motion";

import { toolView, useNavigation } from "@/app/navigation";
import { useConfig } from "@/app/config";
import { ArrowRight } from "@/components/animate-ui/icons/arrow-right";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Button } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { CATEGORY_LABELS, TOOLS } from "@/tools/registry";
import type { ToolCategory, ToolDefinition } from "@/tools/types";
import { greetingFor } from "./greeting";
import { PageLayout, PageSection } from "./PageLayout";

const GREETING_ICON: Record<string, string> = {
  "Bom dia!": "☀️",
  "Boa tarde!": "🌤️",
  "Boa noite!": "🌙",
};

/** Categories in their declared order, each with its tools; empty ones are left out. */
function toolsByCategory(): { category: ToolCategory; tools: ToolDefinition[] }[] {
  return (Object.keys(CATEGORY_LABELS) as ToolCategory[])
    .map((category) => ({ category, tools: TOOLS.filter((tool) => tool.category === category) }))
    .filter((group) => group.tools.length > 0);
}

function ToolCard({ tool }: { tool: ToolDefinition }) {
  const { navigate } = useNavigation();
  const { playSound } = useFolio();
  const { spring, scale } = useMotionTokens();
  const reduce = useShouldReduceMotion();
  const soon = tool.status === "soon";
  const Icon = tool.icon;

  return (
    <AnimateIcon animateOnHover asChild>
      <motion.button
        type="button"
        initial={{ transform: "scale(1)" }}
        whileTap={{ transform: reduce ? "scale(1)" : `scale(${scale.choice})` }}
        transition={spring.press}
        onClick={() => {
          playSound("click");
          navigate(toolView(tool.id));
        }}
        className={cn(
          "group relative flex h-full flex-col items-start gap-4 overflow-hidden rounded-xl border bg-card p-5 text-left shadow-xs",
          "transition-[box-shadow,border-color,translate] duration-200 ease-out hover:-translate-y-0.5 hover:border-foreground/15 hover:shadow-md",
          "outline-none focus-visible:ring-3 focus-visible:ring-ring/50 motion-reduce:hover:translate-y-0",
        )}
      >
        {soon ? (
          <span
            aria-hidden="true"
            className="absolute top-3.5 -right-8 w-28 rotate-45 bg-primary/10 py-0.5 text-center text-[10px] font-semibold tracking-wide text-primary uppercase"
          >
            em breve
          </span>
        ) : null}
        <span
          className={cn(
            "flex size-11 items-center justify-center rounded-lg transition-colors duration-200",
            soon
              ? "bg-muted text-muted-foreground group-hover:text-foreground"
              : "bg-primary/10 text-primary group-hover:bg-primary/15",
          )}
        >
          <Icon size={22} />
        </span>
        <span className="flex flex-col gap-1">
          <span className="font-medium text-foreground">
            {tool.name}
            {soon ? <span className="sr-only"> (em breve)</span> : null}
          </span>
          <span className="text-sm text-muted-foreground">{tool.tagline}</span>
        </span>
      </motion.button>
    </AnimateIcon>
  );
}

function DestinationCallout() {
  const { navigate } = useNavigation();
  const { playSound } = useFolio();
  return (
    <div className="flex flex-col gap-4 rounded-xl border border-dashed border-primary/30 bg-primary/[0.04] p-5 sm:flex-row sm:items-center">
      <AnimateIcon animate loop loopDelay={2400} asChild>
        <span className="flex size-10 shrink-0 items-center justify-center rounded-lg bg-primary/10 text-primary">
          <FolderOpen size={20} />
        </span>
      </AnimateIcon>
      <div className="min-w-0 flex-1">
        <p className="font-medium">Onde eu guardo o que criar?</p>
        <p className="text-sm text-muted-foreground">
          Escolha uma pasta de destino e eu salvo tudo lá. Pode ser qualquer pasta, até um cofre do
          Obsidian.
        </p>
      </div>
      <AnimateIcon animateOnHover asChild>
        <Button
          variant="outline"
          className="shrink-0"
          onClick={() => {
            playSound("click");
            navigate("integrations");
          }}
        >
          Escolher pasta
          <ArrowRight />
        </Button>
      </AnimateIcon>
    </div>
  );
}

export function HomePage() {
  const { config, loading } = useConfig();
  const greeting = greetingFor(new Date().getHours());
  const groups = toolsByCategory();

  const sections = [
    ...(!loading && !config.vault ? [<DestinationCallout key="callout" />] : []),
    ...groups.map(({ category, tools }) => (
      <PageSection key={category} title={CATEGORY_LABELS[category]}>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {tools.map((tool) => (
            <ToolCard key={tool.id} tool={tool} />
          ))}
        </div>
      </PageSection>
    )),
  ];

  return (
    <PageLayout
      icon={GREETING_ICON[greeting] ?? "👋"}
      title={greeting}
      description="Eu sou o Folio, seu canivete suíço para PDFs. Escolha uma ferramenta e eu cuido do resto."
    >
      {sections}
    </PageLayout>
  );
}
