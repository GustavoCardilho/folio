import { AnimateIcon } from "@animate-ui/react/icons";
import { AnimatePresence, motion } from "motion/react";
import {
  blur,
  spring,
  transition,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";
import { LoaderCircle } from "lucide-react";

import { CloudUpload } from "@/components/animate-ui/icons/cloud-upload";
import { FileText } from "@/components/animate-ui/icons/file-text";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Button } from "@/components/ui/button";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { copy } from "./copy";
import { useConverter } from "./converter";

/**
 * The big target. Native drag and drop covers the whole window (Tauri hands us
 * paths, not DOM events), so this zone mirrors the window's drag state and
 * offers explicit pickers for both files and folders.
 */
export function DropZone() {
  const { isDragging, isExpanding, chooseFiles, chooseFolders } = useConverter();
  const { playSound } = useFolio();
  const pop = useTempoTransition(spring.bounce);
  const swap = useTempoTransition(transition.swap);
  const color = useTempoTransition(transition.color);

  return (
    <AnimateIcon animateOnHover animate={isDragging} loop={isDragging} asChild>
      <motion.div
        animate={{ scale: isDragging ? 1.02 : 1 }}
        transition={pop}
        className={cn(
          "group/drop relative flex w-full flex-col items-center overflow-hidden rounded-2xl border-2 border-dashed px-6 py-9 text-center sm:px-8 sm:py-10",
          "transition-[background-color,border-color,box-shadow]",
          isDragging
            ? "border-primary bg-primary/8 shadow-[0_0_0_6px_color-mix(in_oklch,var(--primary)_12%,transparent)]"
            : "border-border bg-card/40 [@media(hover:hover)_and_(pointer:fine)]:hover:border-primary/40 [@media(hover:hover)_and_(pointer:fine)]:hover:bg-accent/30",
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
          {isExpanding ? (
            <LoaderCircle className="size-7 animate-spin motion-reduce:animate-none" aria-hidden />
          ) : (
            <CloudUpload className="size-7" />
          )}
        </motion.span>

        {/* The title swaps with a light blur; the subtitle below stays put. */}
        <span className="relative grid min-h-8 w-full place-items-center">
          <AnimatePresence mode="popLayout" initial={false}>
            <motion.span
              key={isExpanding ? "expanding" : isDragging ? "active" : "idle"}
              initial={{ opacity: 0, filter: blur.surface, y: 4 }}
              animate={{ opacity: 1, filter: "blur(0px)", y: 0, transition: swap }}
              exit={{ opacity: 0, filter: blur.surface, y: -4, transition: swap }}
              className="font-heading text-2xl font-medium tracking-tight"
            >
              {isExpanding ? copy.expanding : isDragging ? copy.dropActive : copy.dropIdle}
            </motion.span>
          </AnimatePresence>
        </span>
        <span className="mt-2 max-w-lg text-sm text-muted-foreground">{copy.dropSubtitle}</span>

        <div className="mt-5 flex flex-wrap items-center justify-center gap-2.5">
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="outline"
              className="bg-background"
              onClick={(event) => {
                playSound("click");
                void chooseFiles(event.currentTarget);
              }}
            >
              <FileText />
              {copy.chooseFiles}
            </Button>
          </AnimateIcon>
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="outline"
              className="bg-background"
              onClick={(event) => {
                playSound("click");
                void chooseFolders(event.currentTarget);
              }}
            >
              <FolderOpen />
              {copy.chooseFolder}
            </Button>
          </AnimateIcon>
        </div>
      </motion.div>
    </AnimateIcon>
  );
}
