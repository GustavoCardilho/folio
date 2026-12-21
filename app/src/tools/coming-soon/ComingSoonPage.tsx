import { useRef, useState } from "react";
import { motion, useInView } from "motion/react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { useShouldReduceMotion } from "@animate-ui/react/utils/motion";

import { Bell } from "@/components/animate-ui/icons/bell";
import { Heart } from "@/components/animate-ui/icons/heart";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { PageLayout } from "@/pages/PageLayout";
import type { ToolDefinition } from "../types";

/**
 * Three sheets floating on top of each other, each on its own slow rhythm.
 * Decoration only: it pauses off screen and stays still under reduced motion.
 */
function StackedPages({ playing }: { playing: boolean }) {
  const reduce = useShouldReduceMotion();
  const move = playing && !reduce;
  const sheets = [
    { rotate: -9, x: -26, y: 10, delay: 0, tone: "bg-muted" },
    { rotate: 6, x: 24, y: 4, delay: 0.6, tone: "bg-card" },
    { rotate: -2, x: 0, y: 0, delay: 1.2, tone: "bg-card" },
  ];

  return (
    <div aria-hidden="true" className="relative mx-auto h-44 w-40">
      {sheets.map((sheet, i) => (
        <motion.div
          key={i}
          className={`absolute inset-x-6 top-4 bottom-2 rounded-lg border shadow-sm ${sheet.tone}`}
          style={{ x: sheet.x }}
          initial={{ y: sheet.y, rotate: sheet.rotate }}
          animate={
            move
              ? { y: [sheet.y, sheet.y - 8, sheet.y], rotate: [sheet.rotate, sheet.rotate + 2, sheet.rotate] }
              : { y: sheet.y, rotate: sheet.rotate }
          }
          transition={
            move
              ? { duration: 3.2, ease: "easeInOut", repeat: Infinity, delay: sheet.delay }
              : { duration: 0.3 }
          }
        >
          {i === sheets.length - 1 ? (
            <div className="flex flex-col gap-1.5 p-3">
              <div className="h-1.5 w-2/3 rounded-full bg-primary/40" />
              <div className="h-1 w-full rounded-full bg-muted-foreground/20" />
              <div className="h-1 w-5/6 rounded-full bg-muted-foreground/20" />
              <div className="h-1 w-full rounded-full bg-muted-foreground/20" />
              <div className="h-1 w-1/2 rounded-full bg-muted-foreground/20" />
              <div className="mt-2 h-6 w-full rounded bg-primary/10" />
              <div className="h-1 w-4/6 rounded-full bg-muted-foreground/20" />
            </div>
          ) : null}
        </motion.div>
      ))}
    </div>
  );
}

/** The friendly placeholder for any tool whose status is "soon". */
export function ComingSoonPage({ tool }: { tool: ToolDefinition }) {
  const { say } = useFolio();
  const [notified, setNotified] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const visible = useInView(stage);
  const Icon = tool.icon;

  function notifyMe() {
    if (notified) {
      say({ tone: "info", text: "Já anotei, prometo! Você fica sabendo antes de todo mundo. 😉" });
      return;
    }
    setNotified(true);
    say({
      tone: "celebrate",
      text: `Combinado! Quando ${tool.name} chegar, eu te aviso aqui mesmo. 💌`,
    });
  }

  return (
    <PageLayout
      icon={
        <span ref={stage} className="text-primary">
          <Icon size={56} animate={visible} loop loopDelay={900} />
        </span>
      }
      title={
        <span className="inline-flex flex-wrap items-center gap-3">
          {tool.name}
          <Badge variant="secondary" className="font-sans text-xs font-medium">
            em breve
          </Badge>
        </span>
      }
      description={tool.tagline}
    >
      <section className="flex flex-col items-center gap-8 rounded-2xl border bg-gradient-to-b from-muted/40 to-transparent px-8 py-12 text-center sm:flex-row sm:text-left">
        <StackedPages playing={visible} />
        <div className="flex flex-1 flex-col items-center gap-3 sm:items-start">
          <h2 className="font-heading text-2xl font-semibold">Estamos construindo isso!</h2>
          <p className="max-w-md text-pretty text-muted-foreground">
            Ainda estou aprendendo esse truque, mas falta pouco. Enquanto isso, as outras
            ferramentas já estão prontas para você.
          </p>
          <AnimateIcon animateOnHover asChild>
            <Button className="mt-2" size="lg" onClick={notifyMe}>
              {notified ? <Heart /> : <Bell />}
              {notified ? "Vou te avisar!" : "Me avise quando chegar"}
            </Button>
          </AnimateIcon>
        </div>
      </section>
    </PageLayout>
  );
}
