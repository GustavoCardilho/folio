import { AnimateIcon } from "@animate-ui/react/icons";
import { AnimatePresence, motion } from "motion/react";
import {
  blur,
  ease,
  spring,
  transition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";
import { useEffect, useRef } from "react";
import { CircleAlert, FileText, LoaderCircle, TriangleAlert } from "lucide-react";

import { BrushCleaning } from "@/components/animate-ui/icons/brush-cleaning";
import { CheckCheck } from "@/components/animate-ui/icons/check-check";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { RotateCw } from "@/components/animate-ui/icons/rotate-cw";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { cn } from "@/lib/utils";
import { usePreferences } from "@/settings/preferences";
import { isActiveStatus, isFinishedStatus } from "@/state";
import type { FileProgressStatus, FileRow } from "@/types";
import { finishedPercent } from "./batch";
import { copy } from "./copy";
import { useConverter } from "./converter";

const PILL_STYLE: Record<FileProgressStatus, string> = {
  queued: "bg-muted text-muted-foreground",
  converting: "bg-primary/12 text-primary",
  written: "bg-success/15 text-success",
  skipped: "bg-warning/18 text-foreground/70",
  error: "bg-destructive/12 text-destructive",
};

/** The status swaps in place with a light blur (rules: a changing label never scales). */
function StatusPill({ status }: { status: FileProgressStatus }) {
  const swap = useTempoTransition(transition.swap);
  return (
    <span className="relative inline-grid min-w-24 justify-items-end">
      <AnimatePresence mode="popLayout" initial={false}>
        <motion.span
          key={status}
          initial={{ opacity: 0, filter: blur.icon }}
          animate={{ opacity: 1, filter: "blur(0px)", transition: swap }}
          exit={{ opacity: 0, filter: blur.icon, transition: swap }}
          className={cn(
            "inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-xs font-medium whitespace-nowrap",
            PILL_STYLE[status],
          )}
        >
          {status === "converting" && <LoaderCircle className="size-3.5 animate-spin" aria-hidden />}
          {status === "written" && <CheckCheck animate className="size-3.5" aria-hidden />}
          {status === "error" && <CircleAlert className="size-3.5" aria-hidden />}
          {copy.status[status]}
        </motion.span>
      </AnimatePresence>
    </span>
  );
}

/** A soft sweep under a converting row: there is no per-file percentage to show. */
function ConvertingSweep() {
  const reduce = useShouldReduceMotion();
  if (reduce) return <span className="absolute inset-x-0 bottom-0 h-0.5 bg-primary/40" />;
  return (
    <span className="absolute inset-x-0 bottom-0 h-0.5 overflow-hidden">
      <motion.span
        className="block h-full w-1/3 rounded-full bg-gradient-to-r from-transparent via-primary to-transparent"
        initial={{ x: "-100%" }}
        animate={{ x: "300%" }}
        transition={{ duration: 1.4, ease: ease.inOut, repeat: Infinity }}
      />
    </span>
  );
}

function QueueRow({ row }: { row: FileRow }) {
  const { retry, openNote } = useConverter();
  const { preferences } = usePreferences();
  const reveal = useTempoTransition(transition.reveal);

  const title = row.title?.trim() ? row.title : row.fileName;
  const sub: string[] = [];
  if (row.title && row.title.trim() !== row.fileName) sub.push(row.fileName);
  if (row.figures !== null) sub.push(copy.figureCount(row.figures));
  if (row.status === "skipped") sub.push(copy.skippedHint);

  const canOpen =
    preferences.obsidianEnabled && row.note && (row.status === "written" || row.status === "skipped");

  return (
    <div className="relative">
      <div className="flex items-center gap-3 px-3 py-2.5">
        <span
          className={cn(
            "grid size-8 shrink-0 place-items-center rounded-lg transition-colors",
            row.status === "written" ? "bg-success/12 text-success" : "bg-muted text-muted-foreground",
          )}
        >
          <FileText className="size-4" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-sm font-medium" title={row.source}>
            {title}
          </div>
          {sub.length > 0 && (
            <div className="truncate text-xs text-muted-foreground" title={row.source}>
              {sub.join(" · ")}
            </div>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          {canOpen && (
            <AnimateIcon animateOnHover asChild>
              <Button variant="ghost" size="sm" onClick={() => void openNote(row.note!)}>
                <ExternalLink />
                {copy.openInObsidian}
              </Button>
            </AnimateIcon>
          )}
          {row.status === "error" && (
            <AnimateIcon animateOnHover asChild>
              <Button variant="ghost" size="sm" onClick={() => void retry(row)}>
                <RotateCw />
                {copy.retry}
              </Button>
            </AnimateIcon>
          )}
          <StatusPill status={row.status} />
        </div>
      </div>

      <AnimatePresence initial={false}>
        {(row.warnings.length > 0 || (row.status === "error" && row.error)) && (
          <motion.div
            initial={{ opacity: 0, height: 0 }}
            animate={{ opacity: 1, height: "auto", transition: reveal }}
            exit={{ opacity: 0, height: 0, transition: reveal }}
            className="overflow-hidden"
          >
            <div className="flex flex-col gap-2 px-3 pb-3 pl-14">
              {row.warnings.length > 0 && (
                <div className="rounded-lg bg-warning/12 px-3 py-2 text-xs">
                  <div className="mb-1 flex items-center gap-1.5 font-medium">
                    <TriangleAlert className="size-3.5 text-warning" />
                    {copy.warningsLabel}
                  </div>
                  <ul className="flex list-disc flex-col gap-0.5 pl-5 text-muted-foreground">
                    {row.warnings.map((warning, index) => (
                      <li key={index}>{warning}</li>
                    ))}
                  </ul>
                </div>
              )}
              {row.status === "error" && row.error && (
                <div className="rounded-lg bg-destructive/8 px-3 py-2 font-mono text-xs break-words text-destructive">
                  {row.error}
                </div>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {row.status === "converting" && <ConvertingSweep />}
    </div>
  );
}

const BURST = Array.from({ length: 18 }, (_, i) => {
  const angle = (i / 18) * Math.PI * 2;
  const distance = 56 + (i % 3) * 22;
  return { x: Math.cos(angle) * distance, y: Math.sin(angle) * distance, round: i % 2 === 0 };
});

/** A little confetti pop, replayed each time `trigger` changes (a batch finished cleanly). */
function Celebration({ trigger }: { trigger: number }) {
  const reduce = useShouldReduceMotion();
  if (trigger === 0 || reduce) return null;
  return (
    <span key={trigger} aria-hidden className="pointer-events-none absolute top-1/2 left-1/2">
      {BURST.map((p, i) => (
        <motion.span
          key={i}
          className={cn(
            "absolute size-2",
            p.round ? "rounded-full bg-primary" : "rotate-45 rounded-[1px] bg-success",
          )}
          initial={{ x: 0, y: 0, opacity: 1, scale: 0.4 }}
          animate={{ x: p.x, y: p.y, opacity: 0, scale: 1 }}
          transition={{ duration: 0.8, ease: ease.out, delay: (i % 4) * 0.02 }}
        />
      ))}
    </span>
  );
}

export function Queue() {
  const { rows, clearFinished, celebration } = useConverter();
  const move = useTempoTransition(spring.reflow);
  const fade = useTempoTransition(transition.fade);
  const enter = useTempoTransition(spring.entrance);
  const bounce = useTempoTransition(spring.bounce);

  const active = rows.filter((row) => isActiveStatus(row.status)).length;
  const hasFinished = rows.some((row) => isFinishedStatus(row.status));
  // Progress counts every row still on screen while something runs.
  const percent = finishedPercent(rows);

  // New files land on top of the queue: bring it into view so the drop visibly "took".
  const sectionRef = useRef<HTMLElement>(null);
  const seen = useRef(rows.length);
  const reduce = useShouldReduceMotion();
  useEffect(() => {
    const grew = rows.length > seen.current;
    seen.current = rows.length;
    if (!grew) return;
    const frame = requestAnimationFrame(() =>
      sectionRef.current?.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "nearest" }),
    );
    return () => cancelAnimationFrame(frame);
  }, [rows.length, reduce]);

  return (
    <AnimatePresence initial={false}>
      {rows.length > 0 && (
        <motion.section
          ref={sectionRef}
          aria-live="polite"
          initial={{ opacity: 0, y: 12 }}
          animate={{ opacity: 1, y: 0, transition: { ...enter, opacity: fade } }}
          exit={{ opacity: 0, y: 8, transition: fade }}
          className="flex flex-col gap-3"
        >
          <div className="flex min-h-8 items-center gap-3 px-2">
            <h2 className="relative font-heading text-lg font-medium">
              {copy.queueTitle}
              <Celebration trigger={celebration} />
            </h2>
            <span className="text-sm text-muted-foreground">
              {copy.fileCount(rows.length)}
              {active > 0 && ` · ${copy.activeCount(active)}`}
            </span>
            <span className="flex-1" />
            <AnimatePresence initial={false}>
              {hasFinished && (
                <motion.span
                  initial={{ opacity: 0, scale: 0.9 }}
                  animate={{ opacity: 1, scale: 1, transition: { ...bounce, opacity: fade } }}
                  exit={{ opacity: 0, scale: 0.9, transition: fade }}
                >
                  <AnimateIcon animateOnHover asChild>
                    <Button variant="ghost" size="sm" onClick={clearFinished}>
                      <BrushCleaning />
                      {copy.clearFinished}
                    </Button>
                  </AnimateIcon>
                </motion.span>
              )}
            </AnimatePresence>
          </div>

          <AnimatePresence initial={false}>
            {active > 0 && (
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1, transition: fade }}
                exit={{ opacity: 0, transition: { ...fade, delay: 0.4 } }}
                className="px-2"
              >
                <Progress value={percent} aria-label={copy.activeCount(active)} />
              </motion.div>
            )}
          </AnimatePresence>

          <ul className="flex flex-col gap-1.5">
            <AnimatePresence mode="popLayout" initial={false}>
              {rows.map((row) => (
                <motion.li
                  key={row.id}
                  layout="position"
                  initial={{ opacity: 0, y: -10, scale: 0.98 }}
                  animate={{ opacity: 1, y: 0, scale: 1, transition: { ...enter, opacity: fade } }}
                  exit={{ opacity: 0, scale: 0.96, transition: fade }}
                  transition={move}
                  className={cn(
                    "overflow-hidden rounded-xl border bg-card transition-colors hover:bg-accent/40",
                    row.status === "error" && "border-destructive/30",
                  )}
                >
                  <QueueRow row={row} />
                </motion.li>
              ))}
            </AnimatePresence>
          </ul>
        </motion.section>
      )}
    </AnimatePresence>
  );
}
