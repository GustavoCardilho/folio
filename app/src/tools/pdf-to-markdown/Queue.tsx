import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { useVirtualizer } from "@tanstack/react-virtual";
import { AnimatePresence, motion } from "motion/react";
import {
  ease,
  spring,
  transition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";
import {
  Ban,
  BookOpen,
  Check,
  CircleAlert,
  FileText,
  LoaderCircle,
  MessageCircle,
  TriangleAlert,
  X as XIcon,
} from "lucide-react";

import { useConfig } from "@/app/config";
import { BrushCleaning } from "@/components/animate-ui/icons/brush-cleaning";
import { ExternalLink } from "@/components/animate-ui/icons/external-link";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { RotateCw } from "@/components/animate-ui/icons/rotate-cw";
import { X } from "@/components/animate-ui/icons/x";
import { SuccessCard, type SuccessCardAction } from "@/components/SuccessCard";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { useAskFolio } from "@/folio/chat";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { usePreferences } from "@/settings/preferences";
import { countByStatus, filterRows } from "@/state";
import type { FileProgressStatus, FileRow, QueueFilter, SkipReason } from "@/types";
import { buildBatchSummary } from "./batch-summary";
import { copy, formatErrorMessage, formatWarnings } from "./copy";
import { useConverter } from "./converter";

const STATUS_ORDER: readonly FileProgressStatus[] = [
  "converting",
  "queued",
  "written",
  "skipped",
  "error",
  "cancelled",
];

const PILL_STYLE: Record<FileProgressStatus, string> = {
  queued: "bg-muted text-muted-foreground",
  converting: "bg-primary/12 text-primary",
  written: "bg-success/15 text-success",
  skipped: "bg-warning/18 text-foreground/80",
  error: "bg-destructive/12 text-destructive",
  cancelled: "bg-muted/80 text-muted-foreground",
};

const DOT_STYLE: Record<FileProgressStatus, string> = {
  queued: "bg-muted-foreground/60",
  converting: "bg-primary",
  written: "bg-success",
  skipped: "bg-warning",
  error: "bg-destructive",
  cancelled: "bg-muted-foreground/45",
};

function StatusPill({
  status,
  skipReason,
}: {
  status: FileProgressStatus;
  skipReason?: SkipReason | null;
}) {
  return (
    <span
      className={cn(
        "inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-xs font-medium whitespace-nowrap transition-colors duration-150",
        PILL_STYLE[status],
      )}
    >
      {status === "converting" && (
        <LoaderCircle className="size-3.5 animate-spin motion-reduce:animate-none" aria-hidden />
      )}
      {status === "written" && <Check className="size-3.5" aria-hidden />}
      {status === "error" && <CircleAlert className="size-3.5" aria-hidden />}
      {status === "cancelled" && <Ban className="size-3" aria-hidden />}
      {copy.statusLabel(status, skipReason)}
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

interface QueueRowProps {
  row: FileRow;
  obsidianEnabled: boolean;
  onReadNote: (notePath: string) => void;
  onOpenObsidian: (notePath: string) => void;
  onRetry: (row: FileRow, sourceButton?: HTMLElement | null) => void;
  onCancel: (id: string) => void;
}

const QueueRow = memo(function QueueRow({
  row,
  obsidianEnabled,
  onReadNote,
  onOpenObsidian,
  onRetry,
  onCancel,
}: QueueRowProps) {
  const title = row.title?.trim() ? row.title : row.fileName;
  const sub: string[] = [];
  if (row.title && row.title.trim() !== row.fileName) sub.push(row.fileName);
  if (row.figures !== null) sub.push(copy.figureCount(row.figures));
  if (row.status === "skipped") sub.push(copy.skippedHint(row.skipReason));
  if (row.status === "cancelled") sub.push(copy.cancelledHint);

  const visibleWarnings = formatWarnings(row.warnings, row.skipReason);
  const visibleError = row.status === "error" && row.error ? formatErrorMessage(row.error) : null;

  const hasNote = Boolean(row.note && (row.status === "written" || row.status === "skipped"));
  const canRetry = row.status === "error" || row.status === "cancelled";

  return (
    <div
      data-row-id={row.id}
      data-status={row.status}
      className={cn(
        "relative overflow-hidden rounded-xl border bg-card transition-colors hover:bg-accent/40",
        row.status === "error" && "border-destructive/30",
        row.status === "cancelled" && "opacity-75",
      )}
    >
      <div className="flex items-center gap-2.5 px-3 py-2.5 sm:gap-3">
        <span
          className={cn(
            "grid size-8 shrink-0 place-items-center rounded-lg transition-colors",
            row.status === "written"
              ? "bg-success/12 text-success"
              : row.status === "error"
                ? "bg-destructive/10 text-destructive"
                : "bg-muted text-muted-foreground",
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

        <div className="flex shrink-0 items-center gap-1">
          {row.status === "queued" && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-7 px-2 text-muted-foreground hover:text-foreground"
              aria-label={`${copy.cancelRow} ${title}`}
              onClick={() => onCancel(row.id)}
            >
              <XIcon className="size-3.5" />
              <span className="hidden sm:inline">{copy.cancelRow}</span>
            </Button>
          )}

          {hasNote && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="h-7 px-2 text-primary hover:bg-primary/10 hover:text-primary"
              onClick={() => onReadNote(row.note!)}
            >
              <BookOpen className="size-3.5" />
              {copy.readNote}
            </Button>
          )}

          {hasNote && obsidianEnabled && (
            <AnimateIcon animateOnHover asChild>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2"
                aria-label={copy.openInObsidian}
                title={copy.openInObsidian}
                onClick={() => onOpenObsidian(row.note!)}
              >
                <ExternalLink />
                <span className="hidden lg:inline">{copy.openInObsidian}</span>
                <span className="hidden sm:inline lg:hidden">Obsidian</span>
              </Button>
            </AnimateIcon>
          )}

          {canRetry && (
            <AnimateIcon animateOnHover asChild>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2"
                onClick={(event) => onRetry(row, event.currentTarget)}
              >
                <RotateCw />
                <span className="hidden sm:inline">{copy.retry}</span>
              </Button>
            </AnimateIcon>
          )}

          <StatusPill status={row.status} skipReason={row.skipReason} />
        </div>
      </div>

      {(visibleWarnings.length > 0 || visibleError) && (
        <div className="flex flex-col gap-2 px-3 pb-3 pl-13 sm:pl-14">
          {visibleWarnings.length > 0 && (
            <div className="rounded-lg bg-warning/12 px-3 py-2 text-xs">
              <div className="mb-1 flex items-center gap-1.5 font-medium">
                <TriangleAlert className="size-3.5 shrink-0 text-warning" />
                {copy.warningsLabel}
              </div>
              <ul className="flex list-disc flex-col gap-0.5 pl-5 text-muted-foreground">
                {visibleWarnings.map((warning, index) => (
                  <li key={index}>{warning}</li>
                ))}
              </ul>
            </div>
          )}
          {visibleError && (
            <div className="rounded-lg bg-destructive/8 px-3 py-2 font-mono text-xs break-words text-destructive">
              {visibleError}
            </div>
          )}
        </div>
      )}

      {row.status === "converting" && <ConvertingSweep />}
    </div>
  );
});

const BURST = Array.from({ length: 18 }, (_, i) => {
  const angle = (i / 18) * Math.PI * 2;
  const distance = 56 + (i % 3) * 22;
  return { x: Math.cos(angle) * distance, y: Math.sin(angle) * distance, round: i % 2 === 0 };
});

/** A little confetti pop, played only when `trigger` advances while mounted. */
function Celebration({ trigger }: { trigger: number }) {
  const reduce = useShouldReduceMotion();
  const seenRef = useRef(trigger);
  const [playKey, setPlayKey] = useState(0);

  useEffect(() => {
    if (trigger > seenRef.current) {
      seenRef.current = trigger;
      setPlayKey(trigger);
    } else {
      seenRef.current = trigger;
    }
  }, [trigger]);

  if (playKey === 0 || reduce) return null;
  return (
    <span key={playKey} aria-hidden className="pointer-events-none absolute top-1/2 left-1/2">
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

/**
 * Throttles screen-reader announcements so 5,000 updates become a handful of
 * calm progress summaries instead of flooding assistive tech.
 */
function useLiveSummary(total: number, counts: ReturnType<typeof countByStatus>): string {
  const active = counts.queued + counts.converting;
  const summary = useMemo(() => copy.liveSummary(total, counts), [total, counts]);
  const [announced, setAnnounced] = useState("");
  const lastActiveRef = useRef(active);
  const lastTotalRef = useRef(total);
  const lastAtRef = useRef(0);

  useEffect(() => {
    const prevActive = lastActiveRef.current;
    const prevTotal = lastTotalRef.current;
    lastActiveRef.current = active;
    lastTotalRef.current = total;

    const milestone =
      total === 0 ||
      prevTotal === 0 ||
      (prevActive > 0 && active === 0) ||
      (prevActive === 0 && active > 0);

    const now = Date.now();
    if (milestone || now - lastAtRef.current >= 2500) {
      lastAtRef.current = now;
      setAnnounced(summary);
      return;
    }

    const timer = window.setTimeout(() => {
      lastAtRef.current = Date.now();
      setAnnounced(summary);
    }, 2500 - (now - lastAtRef.current));
    return () => window.clearTimeout(timer);
  }, [active, total, summary]);

  return announced;
}

export function Queue() {
  const {
    rows,
    retry,
    retryAllFailed,
    cancelOne,
    cancelAll,
    clearFinished,
    readNote,
    openNote,
    revealNote,
    celebration,
    lastBatchOutcome,
    lastBatchSeq,
    shouldFocusBatchResult,
    dismissBatchOutcome,
  } = useConverter();
  const { config } = useConfig();
  const { preferences } = usePreferences();
  const { playSound } = useFolio();
  const askFolioWithFile = useAskFolio();

  const fade = useTempoTransition(transition.fade);
  const enter = useTempoTransition(spring.entrance);
  const reduce = useShouldReduceMotion();

  const [filter, setFilter] = useState<QueueFilter>("all");
  const counts = useMemo(() => countByStatus(rows), [rows]);
  const active = counts.queued + counts.converting;
  const done = rows.length - active;
  const hasFinished = done > 0;
  const percent = rows.length === 0 ? 100 : Math.round((done / rows.length) * 100);

  const destination = useMemo(() => {
    if (!config.vault) return null;
    const sep = config.vault.includes("\\") && !config.vault.includes("/") ? "\\" : "/";
    return `${config.vault.replace(/[\\/]+$/, "")}${sep}${config.folder}`;
  }, [config.vault, config.folder]);

  const batchSummary = useMemo(
    () => (lastBatchOutcome ? buildBatchSummary(lastBatchOutcome, destination) : null),
    [lastBatchOutcome, destination],
  );

  const visibleRows = useMemo(() => filterRows(rows, filter), [rows, filter]);
  const liveSummary = useLiveSummary(rows.length, counts);

  // Reset filter when the queue empties completely.
  useEffect(() => {
    if (rows.length === 0 && filter !== "all") setFilter("all");
  }, [rows.length, filter]);

  // New files land on top of the queue: bring it into view so the drop visibly "took".
  const sectionRef = useRef<HTMLElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const seen = useRef(rows.length);
  useEffect(() => {
    const grew = rows.length > seen.current;
    seen.current = rows.length;
    if (!grew) return;
    scrollRef.current?.scrollTo({ top: 0 });
    const frame = requestAnimationFrame(() =>
      sectionRef.current?.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "nearest" }),
    );
    return () => cancelAnimationFrame(frame);
  }, [rows.length, reduce]);

  const getScrollElement = useCallback(() => scrollRef.current, []);
  const estimateSize = useCallback(() => 64, []);
  const getItemKey = useCallback(
    (index: number) => visibleRows[index]?.id ?? index,
    [visibleRows],
  );

  const virtualizer = useVirtualizer({
    count: visibleRows.length,
    getScrollElement,
    estimateSize,
    overscan: 8,
    getItemKey,
  });

  const handleOpenObsidian = useCallback(
    (notePath: string) => {
      void openNote(notePath);
    },
    [openNote],
  );
  const handleRetry = useCallback(
    (row: FileRow, sourceButton?: HTMLElement | null) => {
      void retry(row, sourceButton);
    },
    [retry],
  );
  const handleCancel = useCallback(
    (id: string) => {
      void cancelOne(id);
    },
    [cancelOne],
  );

  const renderBatchCard = () => {
    if (!batchSummary || !lastBatchOutcome) return null;
    const firstNote = batchSummary.firstNote;
    let primaryAction: SuccessCardAction | undefined;
    const secondaryActions: SuccessCardAction[] = [];

    if (batchSummary.primaryKind === "retry") {
      primaryAction = {
        label: copy.retry,
        icon: RotateCw,
        onClick: () => {
          playSound("click");
          const activeEl =
            document.activeElement instanceof HTMLElement ? document.activeElement : null;
          void retryAllFailed(activeEl);
        },
      };
      if (firstNote) {
        secondaryActions.push({
          label: copy.readNoteAction,
          icon: BookOpen,
          onClick: () => {
            playSound("click");
            readNote(firstNote);
          },
        });
        secondaryActions.push({
          label: copy.revealFolder,
          icon: FolderOpen,
          onClick: () => {
            playSound("click");
            void revealNote(firstNote);
          },
        });
      }
    } else if (batchSummary.primaryKind === "read" && firstNote) {
      primaryAction = {
        label:
          lastBatchOutcome.written > 1 ? copy.readFirstNoteAction : copy.readNoteAction,
        icon: BookOpen,
        onClick: () => {
          playSound("click");
          readNote(firstNote);
        },
      };
      secondaryActions.push({
        label: "Perguntar ao Folio",
        icon: MessageCircle,
        onClick: () => {
          askFolioWithFile(firstNote);
        },
      });
      secondaryActions.push({
        label: copy.revealFolder,
        icon: FolderOpen,
        onClick: () => {
          playSound("click");
          void revealNote(firstNote);
        },
      });
      if (preferences.obsidianEnabled) {
        secondaryActions.push({
          label: copy.openInObsidian,
          icon: ExternalLink,
          onClick: () => {
            playSound("click");
            void openNote(firstNote);
          },
        });
      }
      if (hasFinished) {
        secondaryActions.push({
          label: copy.clearFinished,
          icon: BrushCleaning,
          onClick: () => {
            playSound("click");
            clearFinished();
          },
        });
      }
    }

    return (
      <SuccessCard
        key={lastBatchSeq}
        tone={batchSummary.tone}
        title={batchSummary.title}
        description={batchSummary.description}
        facts={batchSummary.facts}
        primaryAction={primaryAction}
        secondaryActions={secondaryActions}
        onDismiss={dismissBatchOutcome}
        autoFocus={shouldFocusBatchResult}
      />
    );
  };

  return (
    <>
      <p className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {liveSummary}
      </p>

      <AnimatePresence initial={false}>{renderBatchCard()}</AnimatePresence>

      <AnimatePresence initial={false}>
        {rows.length > 0 && (
          <motion.section
            ref={sectionRef}
            aria-label={copy.queueTitle}
            initial={{ opacity: 0, y: 12 }}
            animate={{ opacity: 1, y: 0, transition: { ...enter, opacity: fade } }}
            exit={{ opacity: 0, y: 8, transition: fade }}
            className="flex flex-col gap-3"
          >
            {/* Header & bulk actions */}
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 px-1">
              <div className="flex items-baseline gap-2.5">
                <h2 className="relative font-heading text-lg font-medium">
                  {copy.queueTitle}
                  <Celebration trigger={celebration} />
                </h2>
                <span className="text-sm text-muted-foreground tabular-nums">
                  {copy.fileCount(rows.length)}
                  {active > 0 && ` · ${copy.activeCount(active)}`}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-1">
                {counts.queued > 0 && (
                  <AnimateIcon animateOnHover asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-7 px-2 text-xs"
                      onClick={() => void cancelAll()}
                    >
                      <X />
                      {copy.cancelAll}
                    </Button>
                  </AnimateIcon>
                )}

                {counts.error > 0 && (
                  <AnimateIcon animateOnHover asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-7 px-2 text-xs"
                      onClick={(event) => void retryAllFailed(event.currentTarget)}
                    >
                      <RotateCw />
                      {copy.retryAllFailed}
                    </Button>
                  </AnimateIcon>
                )}

                {hasFinished && (
                  <AnimateIcon animateOnHover asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="h-7 px-2 text-xs"
                      onClick={clearFinished}
                    >
                      <BrushCleaning />
                      {copy.clearFinished}
                    </Button>
                  </AnimateIcon>
                )}
              </div>
            </div>

            {/* Progress bar while active */}
            <AnimatePresence initial={false}>
              {active > 0 && (
                <motion.div
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1, transition: fade }}
                  exit={{ opacity: 0, transition: { ...fade, delay: 0.4 } }}
                  className="flex items-center gap-3 px-1"
                >
                  <Progress
                    value={percent}
                    aria-label={copy.activeCount(active)}
                    className="flex-1"
                  />
                  <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                    {done}/{rows.length}
                  </span>
                </motion.div>
              )}
            </AnimatePresence>

            {/* Status counts & filter chips */}
            <div
              role="group"
              aria-label="Filtrar fila por status"
              className="flex flex-wrap items-center gap-1.5 px-1"
            >
              <button
                type="button"
                aria-pressed={filter === "all"}
                onClick={() => setFilter("all")}
                className={cn(
                  "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-xs font-medium transition-colors",
                  filter === "all"
                    ? "border-primary/40 bg-primary/12 text-foreground"
                    : "border-transparent bg-muted/70 text-muted-foreground hover:bg-accent hover:text-foreground",
                )}
              >
                <span>{copy.filterAll}</span>
                <span className="tabular-nums opacity-75">{rows.length}</span>
              </button>

              {STATUS_ORDER.map((status) => {
                const count = counts[status];
                if (count === 0 && filter !== status) return null;
                const selected = filter === status;
                return (
                  <button
                    key={status}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => setFilter(selected ? "all" : status)}
                    className={cn(
                      "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-xs font-medium transition-colors",
                      selected
                        ? "border-primary/40 bg-primary/12 text-foreground"
                        : "border-transparent bg-muted/70 text-muted-foreground hover:bg-accent hover:text-foreground",
                    )}
                  >
                    <span className={cn("size-1.5 rounded-full", DOT_STYLE[status])} aria-hidden />
                    <span>{copy.status[status]}</span>
                    <span className="tabular-nums opacity-75">{count}</span>
                  </button>
                );
              })}
            </div>

            {/* Bounded virtualized scroll list */}
            {visibleRows.length === 0 ? (
              <div className="flex items-center justify-between rounded-xl border border-dashed px-4 py-6 text-sm text-muted-foreground">
                <span>{copy.emptyFilter}</span>
                <Button type="button" variant="ghost" size="sm" onClick={() => setFilter("all")}>
                  {copy.filterAll}
                </Button>
              </div>
            ) : (
              <div
                ref={scrollRef}
                data-testid="queue-scroll"
                className="max-h-[min(62vh,560px)] overflow-y-auto overscroll-contain rounded-xl pr-1"
              >
                <div
                  role="list"
                  style={{
                    height: `${virtualizer.getTotalSize()}px`,
                    width: "100%",
                    position: "relative",
                  }}
                >
                  {virtualizer.getVirtualItems().map((virtualItem) => {
                    const row = visibleRows[virtualItem.index];
                    return (
                      <div
                        key={virtualItem.key}
                        role="listitem"
                        data-index={virtualItem.index}
                        ref={virtualizer.measureElement}
                        style={{
                          position: "absolute",
                          top: 0,
                          left: 0,
                          width: "100%",
                          transform: `translateY(${virtualItem.start}px)`,
                        }}
                        className="pb-1.5"
                      >
                        <QueueRow
                          row={row}
                          obsidianEnabled={preferences.obsidianEnabled}
                          onReadNote={readNote}
                          onOpenObsidian={handleOpenObsidian}
                          onRetry={handleRetry}
                          onCancel={handleCancel}
                        />
                      </div>
                    );
                  })}
                </div>
              </div>
            )}
          </motion.section>
        )}
      </AnimatePresence>
    </>
  );
}
