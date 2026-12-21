import { AnimateIcon } from "@animate-ui/react/icons";
import { AnimatePresence, motion } from "motion/react";
import {
  blur,
  spring,
  transition,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";

import { CloudUpload } from "@/components/animate-ui/icons/cloud-upload";
import { buttonVariants } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { copy } from "./copy";
import { useConverter } from "./converter";

/**
 * The big target. Native drag and drop covers the whole window (Tauri hands us
 * paths, not DOM events), so this zone mirrors the window's drag state; a click
 * anywhere on it opens the file picker.
 */
export function DropZone() {
  const { isDragging, chooseFiles } = useConverter();
  const { playSound } = useFolio();
  const pop = useTempoTransition(spring.bounce);
  const press = useTempoTransition(spring.press);
  const swap = useTempoTransition(transition.swap);
  const color = useTempoTransition(transition.color);

  return (
    <AnimateIcon animateOnHover animate={isDragging} loop={isDragging} asChild>
      <motion.button
        type="button"
        aria-label={copy.dropIdle}
        onClick={() => {
          playSound("click");
          void chooseFiles();
        }}
        animate={{ scale: isDragging ? 1.025 : 1 }}
        whileTap={{ scale: 0.985, transition: press }}
        transition={pop}
        className={cn(
          "group/drop relative flex w-full cursor-pointer flex-col items-center overflow-hidden rounded-2xl border-2 border-dashed px-8 py-10 text-center outline-none",
          "transition-[background-color,border-color,box-shadow] focus-visible:ring-3 focus-visible:ring-ring/50",
          isDragging
            ? "border-primary bg-primary/8 shadow-[0_0_0_6px_color-mix(in_oklch,var(--primary)_12%,transparent)]"
            : "border-border bg-card/40 [@media(hover:hover)_and_(pointer:fine)]:hover:border-primary/40 [@media(hover:hover)_and_(pointer:fine)]:hover:bg-accent/40",
        )}
        style={{ transitionDuration: `${(color.duration ?? 0.2) * 1000}ms` }}
      >
        <motion.span
          animate={{ y: isDragging ? -6 : 0, scale: isDragging ? 1.12 : 1 }}
          transition={pop}
          className={cn(
            "mb-4 grid size-14 place-items-center rounded-2xl transition-colors",
            isDragging ? "bg-primary text-primary-foreground" : "bg-primary/10 text-primary",
          )}
        >
          <CloudUpload className="size-7" />
        </motion.span>

        {/* The title swaps with a light blur; the subtitle below stays put. */}
        <span className="relative grid h-8 w-full place-items-center">
          <AnimatePresence mode="popLayout" initial={false}>
            <motion.span
              key={isDragging ? "active" : "idle"}
              initial={{ opacity: 0, filter: blur.surface, y: 4 }}
              animate={{ opacity: 1, filter: "blur(0px)", y: 0, transition: swap }}
              exit={{ opacity: 0, filter: blur.surface, y: -4, transition: swap }}
              className="font-heading text-2xl font-medium tracking-tight"
            >
              {isDragging ? copy.dropActive : copy.dropIdle}
            </motion.span>
          </AnimatePresence>
        </span>
        <span className="mt-2 text-sm text-muted-foreground">{copy.dropSubtitle}</span>

        <span className={cn(buttonVariants({ variant: "outline" }), "mt-5 bg-background")}>
          {copy.chooseFiles}
        </span>
      </motion.button>
    </AnimateIcon>
  );
}
