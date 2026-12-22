import { AnimatePresence, motion } from "motion/react";
import {
  scale,
  spring,
  transition as motionTransition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";

import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { useChatStatus } from "./chat";
import { useFolio } from "./folio";
import { Mascot } from "./Mascot";

const STATE_HINT: Record<string, string> = {
  resting: "Conversar com o Folio",
  listening: "Folio está ouvindo",
  thinking: "Folio está pensando…",
  working: "Folio está trabalhando…",
  happy: "Folio respondeu!",
  worried: "Algo precisa da sua atenção no chat",
};

/**
 * The mascot button at the bottom-right of the page column: the friendly entry
 * point into the Folio chat (`Ctrl+J`), reflecting its live state.
 */
export function MascotButton() {
  const { chatOpen, setChatOpen } = usePanel();
  const { mascotState, unreadReplies } = useChatStatus();
  const { playSound } = useFolio();
  const reduce = useShouldReduceMotion();
  const press = useTempoTransition(spring.press);
  const pop = useTempoTransition(spring.pop);
  const popOut = useTempoTransition(motionTransition.popOut);

  const active = mascotState === "thinking" || mascotState === "working";
  const worried = mascotState === "worried";
  const statusLabel = STATE_HINT[mascotState] ?? "Conversar com o Folio";
  const ariaLabel = chatOpen
    ? `Fechar chat do Folio (${statusLabel})`
    : unreadReplies > 0
      ? `${statusLabel}, ${unreadReplies} ${unreadReplies === 1 ? "nova resposta" : "novas respostas"}`
      : `${statusLabel} (Ctrl+J)`;

  const toggle = () => {
    setChatOpen(!chatOpen);
    playSound("toggle");
  };

  return (
    <div className="pointer-events-none absolute right-4 bottom-4 z-30">
      <Tooltip>
        <TooltipTrigger asChild>
          <motion.button
            type="button"
            data-testid="mascot-chat-button"
            data-mascot-state={mascotState}
            aria-label={ariaLabel}
            aria-pressed={chatOpen}
            onClick={toggle}
            whileHover={reduce ? undefined : { y: -2 }}
            whileTap={reduce ? undefined : { scale: scale.press, transition: press }}
            className={cn(
              "pointer-events-auto relative grid size-12 place-items-center rounded-full border bg-background shadow-lg transition-colors outline-none hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50",
              chatOpen && "border-primary/50 bg-primary/[0.06]",
              active && "border-primary/60",
              worried && "border-destructive/50",
            )}
          >
            {active && !reduce ? (
              <motion.span
                aria-hidden="true"
                className="pointer-events-none absolute -inset-1 rounded-full border-2 border-primary/40"
                animate={{ scale: [1, 1.12, 1], opacity: [0.65, 0.15, 0.65] }}
                transition={{ duration: 1.6, repeat: Infinity, ease: "easeInOut" }}
              />
            ) : null}

            <Mascot size={32} expression={mascotState} animate={mascotState} />

            <AnimatePresence>
              {!chatOpen && unreadReplies > 0 ? (
                <motion.span
                  aria-hidden="true"
                  className="absolute -top-1 -right-1 inline-flex h-5 min-w-5 items-center justify-center rounded-full bg-primary px-1.5 text-[11px] font-semibold text-primary-foreground tabular-nums ring-2 ring-background"
                  initial={{ opacity: 0, scale: scale.icon }}
                  animate={{ opacity: 1, scale: 1, transition: pop }}
                  exit={{ opacity: 0, scale: scale.icon, transition: popOut }}
                >
                  {unreadReplies}
                </motion.span>
              ) : null}
            </AnimatePresence>
          </motion.button>
        </TooltipTrigger>
        <TooltipContent side="left" sideOffset={8}>
          <span className="flex items-center gap-2">
            <span>{chatOpen ? "Fechar chat" : statusLabel}</span>
            <kbd className="rounded bg-background/20 px-1 py-0.5 font-mono text-[10px]">Ctrl+J</kbd>
          </span>
        </TooltipContent>
      </Tooltip>
    </div>
  );
}
