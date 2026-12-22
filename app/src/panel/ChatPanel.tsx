import { useEffect, useRef } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";

import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { Mascot } from "@/folio/Mascot";

export interface ChatPanelProps {
  onClose: () => void;
}

/**
 * Temporary placeholder for the Folio chat column, replaced by the chat UI
 * worker in wave 2.
 */
export function ChatPanel({ onClose }: ChatPanelProps) {
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    rootRef.current?.focus({ preventScroll: true });
  }, []);

  return (
    <div
      ref={rootRef}
      tabIndex={-1}
      data-testid="chat-panel"
      className="flex h-full flex-col bg-background outline-none"
    >
      <header className="flex h-13 shrink-0 items-center gap-2 border-b border-border/60 px-3">
        <Mascot size={24} expression="happy" />
        <span className="min-w-0 flex-1 truncate text-[13px] font-medium">Folio</span>
        <AnimateIcon animateOnHover asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            className="shrink-0 text-muted-foreground"
            aria-label="Fechar chat"
            title="Fechar chat (Esc)"
            onClick={onClose}
          >
            <X />
          </Button>
        </AnimateIcon>
      </header>

      <div className="flex flex-1 flex-col items-center justify-center px-6 py-10 text-center">
        <Mascot size={48} expression="happy" />
        <p className="mt-4 max-w-xs text-sm text-pretty text-muted-foreground">
          O chat com o Folio vai aparecer aqui.
        </p>
      </div>
    </div>
  );
}
