import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check } from "lucide-react";
import {
  scale,
  spring,
  transition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";

import { cn } from "@/lib/utils";

/**
 * Tracks a brief inline "Salvo" confirmation next to a setting field.
 * Repeated triggers reset the timer cleanly; cleans up on unmount.
 */
export function useSavedConfirmation(durationMs = 2000): {
  saved: boolean;
  markSaved: () => void;
} {
  const [saved, setSaved] = useState(false);
  const timerRef = useRef<number | null>(null);

  const markSaved = useCallback(() => {
    setSaved(true);
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      setSaved(false);
    }, durationMs);
  }, [durationMs]);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    };
  }, []);

  return { saved, markSaved };
}

/** Small green confirmation pill shown right beside a saved setting. */
export function SavedBadge({
  visible,
  label = "Salvo",
  className,
}: {
  visible: boolean;
  label?: string;
  className?: string;
}) {
  const reduce = useShouldReduceMotion();
  const pop = useTempoTransition(spring.pop);
  const fade = useTempoTransition(transition.fade);

  return (
    <span role="status" aria-live="polite" className={cn("inline-flex shrink-0 items-center", className)}>
      <AnimatePresence initial={false}>
        {visible ? (
          <motion.span
            key="saved"
            initial={reduce ? { opacity: 0 } : { opacity: 0, scale: scale.icon }}
            animate={{ opacity: 1, scale: 1, transition: pop }}
            exit={{ opacity: 0, transition: fade }}
            className="inline-flex items-center gap-1 rounded-full border border-success-border bg-success-surface px-2 py-0.5 text-xs font-medium text-success-foreground"
          >
            <Check className="size-3" aria-hidden="true" />
            {label}
          </motion.span>
        ) : null}
      </AnimatePresence>
    </span>
  );
}
