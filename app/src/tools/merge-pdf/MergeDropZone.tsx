import { useEffect, useRef } from "react";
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
import { useMerger } from "./merger";

/**
 * Drop target for "Mesclar PDFs". Full-size when the list is empty (matching
 * the converter's DropZone) and compact once files are in the list so the
 * reorderable queue gets most of the viewport.
 */
export function MergeDropZone({
  isDragging,
  compact = false,
  focusChooseFilesSeq = 0,
}: {
  isDragging: boolean;
  compact?: boolean;
  focusChooseFilesSeq?: number;
}) {
  const { isExpanding, isMerging, chooseFiles, chooseFolders } = useMerger();
  const { playSound } = useFolio();
  const pop = useTempoTransition(spring.bounce);
  const swap = useTempoTransition(transition.swap);
  const color = useTempoTransition(transition.color);
  const activeDrag = isDragging && !isMerging;
  const chooseFilesRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!compact && focusChooseFilesSeq > 0) {
      chooseFilesRef.current?.focus();
    }
  }, [compact, focusChooseFilesSeq]);

  if (compact) {
    return (
      <AnimateIcon animateOnHover animate={activeDrag} loop={activeDrag} asChild>
        <div
          className={cn(
            "flex flex-wrap items-center justify-between gap-3 rounded-2xl border-2 border-dashed px-4 py-3 transition-[background-color,border-color,box-shadow]",
            activeDrag
              ? "border-primary bg-primary/8 shadow-[0_0_0_4px_color-mix(in_oklch,var(--primary)_12%,transparent)]"
              : isMerging
                ? "border-border/70 bg-muted/30 opacity-75"
                : "border-border bg-card/40 [@media(hover:hover)_and_(pointer:fine)]:hover:border-primary/35 [@media(hover:hover)_and_(pointer:fine)]:hover:bg-accent/25",
          )}
          style={{ transitionDuration: `${(color.duration ?? 0.2) * 1000}ms` }}
        >
          <div className="flex min-w-0 flex-1 items-center gap-3">
            <span
              className={cn(
                "grid size-9 shrink-0 place-items-center rounded-xl transition-colors",
                activeDrag ? "bg-primary text-primary-foreground" : "bg-primary/10 text-primary",
              )}
            >
              {isExpanding ? (
                <LoaderCircle className="size-4.5 animate-spin motion-reduce:animate-none" aria-hidden />
              ) : (
                <CloudUpload className="size-4.5" />
              )}
            </span>
            <span className="min-w-0 text-sm text-muted-foreground">
              {isExpanding
                ? copy.expanding
                : isMerging
                  ? copy.dropLocked
                  : activeDrag
                    ? copy.dropCompactActive
                    : copy.dropCompactIdle}
            </span>
          </div>

          <div className="flex shrink-0 flex-wrap items-center gap-2">
            <AnimateIcon animateOnHover asChild>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="bg-background"
                disabled={isMerging}
                onClick={() => {
                  playSound("click");
                  void chooseFiles();
                }}
              >
                <FileText />
                {copy.addFiles}
              </Button>
            </AnimateIcon>
            <AnimateIcon animateOnHover asChild>
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="bg-background"
                disabled={isMerging}
                onClick={() => {
                  playSound("click");
                  void chooseFolders();
                }}
              >
                <FolderOpen />
                {copy.addFolder}
              </Button>
            </AnimateIcon>
          </div>
        </div>
      </AnimateIcon>
    );
  }

  return (
    <AnimateIcon animateOnHover animate={activeDrag} loop={activeDrag} asChild>
      <motion.div
        animate={{ scale: activeDrag ? 1.02 : 1 }}
        transition={pop}
        className={cn(
          "group/drop relative flex w-full flex-col items-center overflow-hidden rounded-2xl border-2 border-dashed px-6 py-9 text-center sm:px-8 sm:py-10",
          "transition-[background-color,border-color,box-shadow]",
          activeDrag
            ? "border-primary bg-primary/8 shadow-[0_0_0_6px_color-mix(in_oklch,var(--primary)_12%,transparent)]"
            : "border-border bg-card/40 [@media(hover:hover)_and_(pointer:fine)]:hover:border-primary/40 [@media(hover:hover)_and_(pointer:fine)]:hover:bg-accent/30",
        )}
        style={{ transitionDuration: `${(color.duration ?? 0.2) * 1000}ms` }}
      >
        <motion.span
          animate={{ y: activeDrag ? -6 : 0, scale: activeDrag ? 1.12 : 1 }}
          transition={pop}
          className={cn(
            "mb-4 grid size-14 place-items-center rounded-2xl transition-colors",
            activeDrag ? "bg-primary text-primary-foreground" : "bg-primary/10 text-primary",
          )}
        >
          {isExpanding ? (
            <LoaderCircle className="size-7 animate-spin motion-reduce:animate-none" aria-hidden />
          ) : (
            <CloudUpload className="size-7" />
          )}
        </motion.span>

        <span className="relative grid min-h-8 w-full place-items-center">
          <AnimatePresence mode="popLayout" initial={false}>
            <motion.span
              key={isExpanding ? "expanding" : activeDrag ? "active" : "idle"}
              initial={{ opacity: 0, filter: blur.surface, y: 4 }}
              animate={{ opacity: 1, filter: "blur(0px)", y: 0, transition: swap }}
              exit={{ opacity: 0, filter: blur.surface, y: -4, transition: swap }}
              className="font-heading text-2xl font-medium tracking-tight"
            >
              {isExpanding ? copy.expanding : activeDrag ? copy.dropActive : copy.dropIdle}
            </motion.span>
          </AnimatePresence>
        </span>
        <span className="mt-2 max-w-lg text-sm text-muted-foreground">{copy.dropSubtitle}</span>

        <div className="mt-5 flex flex-wrap items-center justify-center gap-2.5">
          <AnimateIcon animateOnHover asChild>
            <Button
              ref={chooseFilesRef}
              type="button"
              variant="outline"
              className="bg-background"
              disabled={isMerging}
              onClick={() => {
                playSound("click");
                void chooseFiles();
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
              disabled={isMerging}
              onClick={() => {
                playSound("click");
                void chooseFolders();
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
