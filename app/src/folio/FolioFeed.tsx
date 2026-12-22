import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type Ref,
  type RefObject,
} from "react";
import { AnimatePresence, LayoutGroup, motion, useAnimate, useIsPresent } from "motion/react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { SlidingNumber } from "@animate-ui/react/primitives/texts/sliding-number";
import {
  blur,
  ReducedMotionConfig,
  scale,
  spring,
  transition as motionTransition,
  useShouldReduceMotion,
  useTempoTransition,
} from "@animate-ui/react/utils/motion";
import { Check, CircleAlert, LoaderCircle, MessageCircle } from "lucide-react";

import { revealFile } from "@/api";
import { ChevronDown } from "@/components/animate-ui/icons/chevron-down";
import { X } from "@/components/animate-ui/icons/x";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import { Message, MessageAvatar, MessageContent, MessageGroup } from "@/components/ui/message";
import { Progress } from "@/components/ui/progress";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useNavigation } from "@/app/navigation";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { useAskFolio } from "./chat";
import {
  autoDismissDelay,
  expressionForTone,
  groupMessages,
  MAX_VISIBLE,
  placeFeed,
  TYPING_MS,
  unreadMessages,
  type Box,
  type FeedPlacement,
} from "./feed";
import { useFolio, type FolioMessage, type FolioTone } from "./folio";
import { useLiveEvents } from "./live";
import { describeLiveJob, type LiveJobState } from "./live-events";
import { Mascot } from "./Mascot";

export interface FolioFeedProps {
  /**
   * `"floating"` sits above the bottom-right mascot button when chat is closed;
   * `"inline"` renders inside the open chat column so Folio's notices and live
   * job cards always show where the user is looking.
   */
  variant?: "floating" | "inline";
}

/**
 * "Folio speaking": a conversation dock for Folio's messages and live CLI/chat
 * job cards. Never covers the bottom-right mascot button or page actions.
 */
export function FolioFeed({ variant = "floating" }: FolioFeedProps) {
  const { messages, dismiss, clear, playSound } = useFolio();
  const { liveJobs, dismissLiveJob, clearLiveJobs } = useLiveEvents();
  const { chatOpen, openDocument } = usePanel();
  const askFolioWithFile = useAskFolio();
  const [collapsed, setCollapsed] = useState(false);
  const [seenWhenCollapsed, setSeenWhenCollapsed] = useState<ReadonlySet<string>>(new Set());
  const [hovered, setHovered] = useState(false);
  const revealed = useRevealed(messages);
  const { view } = useNavigation();
  const sectionRef = useRef<HTMLElement>(null);
  /** The user opened it over whatever is there; leaving the page forgets that. */
  const [forcedOn, setForcedOn] = useState<string | null>(null);
  const forced = forcedOn === view;

  const visible = messages.filter((m) => revealed.has(m.id));
  const pending = messages.filter((m) => !revealed.has(m.id));
  const shown = visible.slice(-MAX_VISIBLE);
  const hiddenCount = visible.length - shown.length;
  const unread = collapsed ? unreadMessages(messages, seenWhenCollapsed) : [];
  const activeLiveJobs = liveJobs.filter((j) => j.phase === "started" || j.phase === "progress");
  const hasAnything = shown.length > 0 || pending.length > 0 || liveJobs.length > 0;

  // Render in only one place at a time: inline inside chat when open, floating when closed.
  const hiddenByPlacement =
    (variant === "floating" && chatOpen) || (variant === "inline" && !chatOpen);

  const fits = usePlacement(sectionRef, variant === "floating" && !hiddenByPlacement && hasAnything);
  const placement: FeedPlacement = forced && !collapsed ? "open" : fits.stack;
  const tucked = collapsed || placement !== "open";
  const seenInLine = !collapsed && placement === "line";

  useAutoDismiss(
    seenInLine ? shown.slice(-1) : shown,
    hovered || (tucked && !seenInLine) || hiddenByPlacement,
    dismiss,
  );

  const collapse = useCallback(() => {
    setSeenWhenCollapsed(new Set(messages.map((m) => m.id)));
    setCollapsed(true);
    setForcedOn(null);
    setHovered(false);
    playSound("toggle");
  }, [messages, playSound]);

  const expand = useCallback(() => {
    setCollapsed(false);
    setForcedOn(view);
    playSound("toggle");
  }, [playSound, view]);

  const dismissOne = useCallback(
    (id: string) => {
      dismiss(id);
      playSound("click");
    },
    [dismiss, playSound],
  );

  const clearAll = useCallback(() => {
    clear();
    clearLiveJobs();
    playSound("click");
  }, [clear, clearLiveJobs, playSound]);

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !collapsed && variant === "floating") {
      event.stopPropagation();
      collapse();
    }
  };

  if (hiddenByPlacement) return null;

  const open = !collapsed && hasAnything;

  if (variant === "inline") {
    if (!hasAnything) return null;
    return (
      <ReducedMotionConfig>
        <section
          aria-label="Mensagens do Folio"
          data-testid="folio-feed-inline"
          className="max-h-56 shrink-0 overflow-y-auto border-t border-border/60 bg-muted/25 px-3 py-2"
          onPointerEnter={() => setHovered(true)}
          onPointerLeave={() => setHovered(false)}
          onFocus={() => setHovered(true)}
          onBlur={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setHovered(false);
          }}
        >
          <div className="flex flex-col gap-1.5">
            {liveJobs.map((job) => (
              <LiveJobCard
                key={job.run}
                job={job}
                compact
                onOpenDoc={openDocument}
                onAskFolio={askFolioWithFile}
                onDismiss={dismissLiveJob}
              />
            ))}
            {shown.map((message) => (
              <FeedBubble
                key={message.id}
                message={message}
                isLast
                onDismiss={dismissOne}
              />
            ))}
          </div>
        </section>
      </ReducedMotionConfig>
    );
  }

  const latest = shown.at(-1);
  const lineText = collapsed
    ? "Avisos do Folio"
    : (latest?.text ?? (liveJobs.length > 0 ? describeLiveJob(liveJobs.at(-1)!).title : ""));
  const count = collapsed ? unread.length + activeLiveJobs.length : visible.length + liveJobs.length;
  const hasError = (collapsed ? unread : shown).some((m) => m.tone === "error");

  return (
    <ReducedMotionConfig>
      <section
        ref={sectionRef}
        aria-label="Mensagens do Folio"
        data-testid="folio-feed-floating"
        data-placement={open ? placement : "closed"}
        className="pointer-events-none absolute right-4 bottom-[4.75rem] z-30 flex w-[min(23rem,calc(100%-2rem))] flex-col items-end"
        onKeyDown={onKeyDown}
      >
        <AnimatePresence mode="popLayout" initial={false}>
          {open ? (
            <Stack
              key="stack"
              // Kept in place, unseen, so its size is known when there is room again.
              hidden={tucked}
              shown={shown}
              typing={pending[0]}
              liveJobs={liveJobs}
              hiddenCount={hiddenCount}
              onHoverChange={setHovered}
              onCollapse={collapse}
              onClear={clearAll}
              onDismiss={dismissOne}
              onOpenDoc={openDocument}
              onAskFolio={askFolioWithFile}
              onDismissLiveJob={dismissLiveJob}
            />
          ) : null}
        </AnimatePresence>
      </section>
      <AnimatePresence initial={false}>
        {tucked && hasAnything && (lineText || count > 0) ? (
          <TuckedFeed
            key="tucked"
            badge={(collapsed ? fits.line : placement) === "badge"}
            text={lineText}
            announce={!collapsed}
            count={count}
            hasError={hasError}
            onExpand={expand}
          />
        ) : null}
      </AnimatePresence>
    </ReducedMotionConfig>
  );
}

/* ------------------------------------------------------------------------ */
/* Placement                                                                 */
/* ------------------------------------------------------------------------ */

/** Where the line beside the mascot sits, from the column's bottom right. */
const LINE = { right: 72, bottom: 22, width: 256, height: 36 };

/** A page's main actions: its filled buttons. */
const MAIN_ACTIONS = '[data-slot="button"][data-variant="default"]';

/**
 * How much of the feed fits without sitting over a main action of the page.
 * Follows scrolling, resizing and whatever the page shows next.
 */
function usePlacement(
  sectionRef: RefObject<HTMLElement | null>,
  active: boolean,
): { stack: FeedPlacement; line: FeedPlacement } {
  const [placement, setPlacement] = useState<{ stack: FeedPlacement; line: FeedPlacement }>({
    stack: "open",
    line: "line",
  });

  useLayoutEffect(() => {
    const section = sectionRef.current;
    const column = section?.parentElement;
    if (!active || !section || !column) return;

    const measure = () => {
      const area = column.getBoundingClientRect();
      const anchor = section.getBoundingClientRect();
      const stack = section.querySelector<HTMLElement>("[data-feed-stack]");
      const actions: Box[] = [];
      for (const el of column.querySelectorAll<HTMLElement>(MAIN_ACTIONS)) {
        if (section.contains(el)) continue;
        const box = el.getBoundingClientRect();
        if (box.width > 0 && box.bottom > area.top && box.top < area.bottom) actions.push(box);
      }
      // Laid-out size, not the one mid-animation.
      const stackBox: Box | null = stack && {
        left: anchor.right - stack.offsetWidth,
        top: anchor.bottom - stack.offsetHeight,
        right: anchor.right,
        bottom: anchor.bottom,
      };
      const lineBox: Box = {
        left: Math.max(area.left, area.right - LINE.right - LINE.width),
        top: area.bottom - LINE.bottom - LINE.height,
        right: area.right - LINE.right,
        bottom: area.bottom - LINE.bottom,
      };
      const line = placeFeed(null, lineBox, actions);
      const next = stackBox ? placeFeed(stackBox, lineBox, actions) : line;
      setPlacement((prev) => (prev.stack === next && prev.line === line ? prev : { stack: next, line }));
    };

    let frame = 0;
    const schedule = () => {
      if (frame !== 0) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        measure();
      });
    };
    measure();
    const resize = new ResizeObserver(schedule);
    resize.observe(column);
    resize.observe(section);
    const mutation = new MutationObserver(schedule);
    mutation.observe(column, { childList: true, subtree: true });
    column.addEventListener("scroll", schedule, { capture: true, passive: true });
    return () => {
      cancelAnimationFrame(frame);
      resize.disconnect();
      mutation.disconnect();
      column.removeEventListener("scroll", schedule, { capture: true });
    };
  }, [active, sectionRef]);

  return placement;
}

/* ------------------------------------------------------------------------ */
/* Timing                                                                    */
/* ------------------------------------------------------------------------ */

/**
 * Ids of the messages whose bubble is out. A new message stays "typing" for
 * TYPING_MS first; messages already there when the feed mounts show at once.
 * `say` stays synchronous: only the drawing waits.
 */
function useRevealed(messages: FolioMessage[]): ReadonlySet<string> {
  const [revealed, setRevealed] = useState<ReadonlySet<string>>(() => new Set(messages.map((m) => m.id)));
  const scheduled = useRef(new Set<string>());

  useEffect(() => {
    const fresh = messages.filter((m) => !revealed.has(m.id) && !scheduled.current.has(m.id));
    if (fresh.length === 0) return;
    for (const m of fresh) scheduled.current.add(m.id);
    // Timers are not cleared on re-render: a message keeps its own reveal time.
    window.setTimeout(() => {
      setRevealed((prev) => {
        const next = new Set(prev);
        for (const m of fresh) {
          next.add(m.id);
          scheduled.current.delete(m.id);
        }
        return next;
      });
    }, TYPING_MS);
  }, [messages, revealed]);

  return revealed;
}

/**
 * Dismiss shown messages once their time is up. Paused while the pointer or
 * focus is on the dock, or while it is collapsed: a message nobody saw does
 * not leave. Remaining time carries over across pauses.
 */
function useAutoDismiss(shown: FolioMessage[], paused: boolean, dismiss: (id: string) => void) {
  const remaining = useRef(new Map<string, number>());
  const ids = shown.map((m) => m.id).join("|");

  useEffect(() => {
    if (paused) return;
    const started = Date.now();
    const timed = shown.flatMap((m) => {
      const delay = autoDismissDelay(m);
      if (delay === null) return [];
      const left = remaining.current.get(m.id) ?? delay;
      return [{ id: m.id, left, timer: window.setTimeout(() => dismiss(m.id), left) }];
    });
    return () => {
      const elapsed = Date.now() - started;
      const next = new Map<string, number>();
      for (const t of timed) {
        window.clearTimeout(t.timer);
        next.set(t.id, Math.max(0, t.left - elapsed));
      }
      remaining.current = next;
    };
    // `ids` stands for `shown`; the messages themselves never change in place.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ids, paused, dismiss]);
}

/* ------------------------------------------------------------------------ */
/* Expanded stack                                                            */
/* ------------------------------------------------------------------------ */

type Row =
  | { kind: "message"; id: string; createdAt: number; message: FolioMessage }
  | { kind: "typing"; id: string; createdAt: number };

function Stack({
  hidden,
  shown,
  typing,
  liveJobs,
  hiddenCount,
  onHoverChange,
  onCollapse,
  onClear,
  onDismiss,
  onOpenDoc,
  onAskFolio,
  onDismissLiveJob,
  ref,
}: {
  hidden: boolean;
  shown: FolioMessage[];
  typing: FolioMessage | undefined;
  liveJobs: LiveJobState[];
  hiddenCount: number;
  onHoverChange: (hovered: boolean) => void;
  onCollapse: () => void;
  onClear: () => void;
  onDismiss: (id: string) => void;
  onOpenDoc: (doc: { kind: "pdf" | "note"; path: string }) => void;
  onAskFolio: (path: string) => void;
  onDismissLiveJob: (run: string) => void;
  ref?: Ref<HTMLDivElement>;
}) {
  const enter = useTempoTransition(spring.toast);
  const leave = useTempoTransition(motionTransition.dismiss);

  const rows: Row[] = shown.map((m) => ({ kind: "message", id: m.id, createdAt: m.createdAt, message: m }));
  // The typing row takes the pending message's id, so it turns into that bubble in place.
  if (typing) rows.push({ kind: "typing", id: typing.id, createdAt: typing.createdAt });
  const groups = groupMessages(rows);
  const total = shown.length + hiddenCount + liveJobs.length;

  return (
    <motion.div
      ref={ref}
      data-feed-stack=""
      className={cn(
        "flex w-full flex-col items-end gap-1.5",
        hidden ? "invisible" : "pointer-events-auto",
      )}
      style={{ originX: 1, originY: 1 }}
      initial={{ opacity: 0, scale: scale.toast, filter: blur.surface }}
      animate={{ opacity: 1, scale: 1, filter: "blur(0px)", transition: enter }}
      exit={{ opacity: 0, scale: scale.toast, filter: blur.surface, transition: leave }}
      onPointerEnter={() => onHoverChange(true)}
      onPointerLeave={() => onHoverChange(false)}
      onFocus={() => onHoverChange(true)}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) onHoverChange(false);
      }}
    >
      <Toolbar hiddenCount={hiddenCount} canClear={total > 1} onCollapse={onCollapse} onClear={onClear} />

      {liveJobs.length > 0 ? (
        <div className="flex w-full flex-col gap-1.5" data-testid="live-job-cards">
          {liveJobs.map((job) => (
            <LiveJobCard
              key={job.run}
              job={job}
              onOpenDoc={onOpenDoc}
              onAskFolio={onAskFolio}
              onDismiss={onDismissLiveJob}
            />
          ))}
        </div>
      ) : null}

      {groups.length > 0 ? (
        <LayoutGroup>
          <MessageGroup className="w-full gap-0" role="log" aria-live="polite" aria-relevant="additions">
            <AnimatePresence initial={false} mode="popLayout">
              {groups.flatMap((group, g) => {
                const last = group.items[group.items.length - 1];
                const tone = last.kind === "message" ? last.message.tone : "info";
                return group.items.map((row, i) => (
                  <motion.div
                    key={row.id}
                    layout="position"
                    className={cn("w-full", i === 0 && g > 0 ? "pt-3" : i > 0 && "pt-1")}
                    style={{ originX: 0, originY: 1 }}
                    initial={{ opacity: 0, y: "150%", scale: scale.toast, filter: blur.surface }}
                    animate={{ opacity: 1, y: 0, scale: 1, filter: "blur(0px)", transition: enter }}
                    exit={{ opacity: 0, scale: scale.toast, filter: blur.surface, transition: leave }}
                    transition={enter}
                  >
                    <FeedRow
                      row={row}
                      isLast={row === last}
                      groupKey={group.key}
                      avatarTone={tone}
                      typingAvatar={last.kind === "typing"}
                      onDismiss={onDismiss}
                    />
                  </motion.div>
                ));
              })}
            </AnimatePresence>
          </MessageGroup>
        </LayoutGroup>
      ) : null}
    </motion.div>
  );
}

/** One updating card per CLI/chat/automation job run. */
function LiveJobCard({
  job,
  compact = false,
  onOpenDoc,
  onAskFolio,
  onDismiss,
}: {
  job: LiveJobState;
  compact?: boolean;
  onOpenDoc: (doc: { kind: "pdf" | "note"; path: string }) => void;
  onAskFolio: (path: string) => void;
  onDismiss: (run: string) => void;
}) {
  const { say, playSound } = useFolio();
  const info = describeLiveJob(job);
  const percent =
    job.total > 0 ? Math.min(100, Math.round((job.done / job.total) * 100)) : 0;

  const isSuccess = info.tone === "success";
  const isError = info.tone === "error";
  const isProgress = info.tone === "progress";

  const reveal = (path: string) => {
    playSound("click");
    void revealFile(path).catch((err) => {
      say({
        tone: "error",
        text: "Não consegui abrir a pasta do arquivo.",
        detail: err instanceof Error ? err.message : String(err),
      });
    });
  };

  return (
    <div
      role={isError ? "alert" : isProgress ? "group" : "status"}
      aria-label={isProgress ? info.title : undefined}
      data-testid="live-job-card"
      data-run={job.run}
      data-phase={job.phase}
      className={cn(
        "relative w-full rounded-xl border text-xs shadow-md transition-colors",
        compact ? "px-3 py-2 shadow-2xs" : "px-3.5 py-2.5",
        isSuccess &&
          "border-success-border bg-success-surface text-success-foreground",
        isError &&
          "border-destructive/30 bg-[color-mix(in_oklch,var(--destructive)_11%,var(--background))] text-foreground dark:bg-[color-mix(in_oklch,var(--destructive)_20%,var(--background))]",
        isProgress && "border-border/70 bg-card text-foreground",
      )}
    >
      <div className="flex items-start gap-2 pr-5">
        <span className="mt-0.5 shrink-0" aria-hidden="true">
          {isProgress ? (
            <LoaderCircle className="size-3.5 animate-spin text-primary motion-reduce:animate-none" />
          ) : isSuccess ? (
            <Check className="size-3.5 text-success-foreground" />
          ) : (
            <CircleAlert className="size-3.5 text-destructive" />
          )}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="font-medium text-pretty">{info.title}</span>
            <span className="rounded-full bg-background/60 px-1.5 py-0.2 text-[10px] text-muted-foreground">
              {info.originLabel}
            </span>
          </div>
          {info.subtitle ? (
            <p
              className={cn(
                "mt-0.5 truncate text-[11px]",
                isSuccess ? "text-success-foreground/85" : "text-muted-foreground",
              )}
              title={info.subtitle}
            >
              {info.subtitle}
            </p>
          ) : null}
        </div>
      </div>

      {isProgress && job.total > 0 ? (
        <div className="mt-2 flex items-center gap-2">
          <Progress value={percent} className="h-1.5 flex-1" />
          <span className="shrink-0 text-[10px] text-muted-foreground tabular-nums">
            {job.done}/{job.total}
          </span>
        </div>
      ) : null}

      {isSuccess && info.primaryOutput ? (
        <div className="mt-2 flex flex-wrap gap-1.5">
          <Button
            type="button"
            size="xs"
            variant="outline"
            className="h-6 rounded-full border-success-border bg-background/85 px-2.5 text-[11px] text-foreground hover:bg-background dark:bg-background/45 dark:hover:bg-background/70"
            onClick={() => {
              playSound("click");
              onOpenDoc(info.primaryOutput!);
              onDismiss(job.run);
            }}
          >
            {info.primaryOutput.kind === "pdf" ? "Ver PDF" : "Ler nota"}
          </Button>
          <Button
            type="button"
            size="xs"
            variant="outline"
            className="h-6 rounded-full border-success-border bg-background/85 px-2.5 text-[11px] text-foreground hover:bg-background dark:bg-background/45 dark:hover:bg-background/70"
            onClick={() => reveal(info.primaryOutput!.path)}
          >
            Mostrar na pasta
          </Button>
          <Button
            type="button"
            size="xs"
            variant="outline"
            className="h-6 rounded-full border-success-border bg-background/85 px-2.5 text-[11px] text-foreground hover:bg-background dark:bg-background/45 dark:hover:bg-background/70"
            onClick={() => {
              onAskFolio(info.primaryOutput!.path);
              onDismiss(job.run);
            }}
          >
            <MessageCircle className="size-3" />
            Perguntar ao Folio
          </Button>
        </div>
      ) : null}

      {/* A command closed by force never says it ended, so any card can go. */}
      <button
        type="button"
        aria-label="Dispensar cartão"
        onClick={() => onDismiss(job.run)}
        className={cn(
          "absolute top-2 right-2 grid size-5 place-items-center rounded-full transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
          isError
            ? "text-destructive/75 hover:bg-destructive/10 hover:text-destructive"
            : isProgress
              ? "text-muted-foreground hover:bg-foreground/10 hover:text-foreground"
              : "text-success-foreground/75 hover:bg-success-foreground/10 hover:text-success-foreground",
        )}
      >
        <X className="size-3" />
      </button>
    </div>
  );
}

function Toolbar({
  hiddenCount,
  canClear,
  onCollapse,
  onClear,
}: {
  hiddenCount: number;
  canClear: boolean;
  onCollapse: () => void;
  onClear: () => void;
}) {
  return (
    <div className="flex items-center gap-1 rounded-full border bg-background/80 px-1 py-0.5 text-xs text-muted-foreground shadow-xs backdrop-blur-sm">
      {hiddenCount > 0 && <span className="px-1.5">+{hiddenCount} anteriores</span>}
      {canClear && (
        <Button variant="ghost" size="xs" className="rounded-full text-muted-foreground" onClick={onClear}>
          Limpar tudo
        </Button>
      )}
      <Tooltip>
        <AnimateIcon animateOnHover asChild>
          <TooltipTrigger asChild>
            <Button
              variant="ghost"
              size="icon-xs"
              className="rounded-full text-muted-foreground"
              aria-label="Minimizar o Folio"
              onClick={onCollapse}
            >
              <ChevronDown />
            </Button>
          </TooltipTrigger>
        </AnimateIcon>
        <TooltipContent side="top">Minimizar (Esc)</TooltipContent>
      </Tooltip>
    </div>
  );
}

const BUBBLE_VARIANT: Record<FolioTone, "muted" | "tinted" | "outline" | "destructive"> = {
  info: "muted",
  success: "outline",
  celebrate: "outline",
  warning: "outline",
  error: "destructive",
};

/** Success and celebrate bubbles use the shared green surface tokens. */
const SUCCESS_BUBBLE =
  "*:data-[slot=bubble-content]:border-success-border *:data-[slot=bubble-content]:bg-success-surface *:data-[slot=bubble-content]:text-success-foreground";

/** Error bubbles use an opaque surface so floating bubbles stay readable over content. */
const ERROR_BUBBLE =
  "*:data-[slot=bubble-content]:border-destructive/30 *:data-[slot=bubble-content]:bg-[color-mix(in_oklch,var(--destructive)_11%,var(--background))] dark:*:data-[slot=bubble-content]:bg-[color-mix(in_oklch,var(--destructive)_20%,var(--background))]";

/** Warnings have no Bubble variant: a warm amber tint on the outline one. */
const WARNING_BUBBLE =
  "*:data-[slot=bubble-content]:border-warning/40 *:data-[slot=bubble-content]:bg-[color-mix(in_oklch,var(--warning)_14%,var(--background))]";

function FeedRow({
  row,
  isLast,
  groupKey,
  avatarTone,
  typingAvatar,
  onDismiss,
}: {
  row: Row;
  isLast: boolean;
  groupKey: string;
  avatarTone: FolioTone;
  typingAvatar: boolean;
  onDismiss: (id: string) => void;
}) {
  const glide = useTempoTransition(spring.toast);
  const swap = useTempoTransition(motionTransition.swap);
  return (
    <Message className="items-end">
      {/* One avatar per group, under its newest bubble; it glides down as the group grows. */}
      <MessageAvatar className="size-8 min-w-8 overflow-visible rounded-none bg-transparent">
        {isLast && (
          <motion.span layoutId={`folio-avatar-${groupKey}`} className="flex" transition={glide}>
            <Mascot
              size={32}
              expression={typingAvatar ? "talking" : expressionForTone(avatarTone)}
              animate={typingAvatar ? undefined : row.id}
            />
          </motion.span>
        )}
      </MessageAvatar>
      <MessageContent className="min-w-0">
        <AnimatePresence mode="popLayout" initial={false}>
          <motion.div
            key={row.kind}
            className="min-w-0"
            initial={{ opacity: 0, filter: blur.icon }}
            animate={{ opacity: 1, filter: "blur(0px)", transition: swap }}
            exit={{ opacity: 0, filter: blur.icon, transition: swap }}
          >
            {row.kind === "typing" ? (
              <TypingBubble />
            ) : (
              <FeedBubble message={row.message} isLast={isLast} onDismiss={onDismiss} />
            )}
          </motion.div>
        </AnimatePresence>
      </MessageContent>
    </Message>
  );
}

function TypingBubble() {
  const reduce = useShouldReduceMotion();
  return (
    <Bubble variant="muted" className="max-w-full">
      <BubbleContent className="flex items-center gap-1 rounded-bl-sm border-border/60 px-3.5 py-3 shadow-md" aria-label="Folio está digitando">
        {[0, 1, 2].map((i) => (
          <motion.span
            key={i}
            className="size-1.5 rounded-full bg-muted-foreground"
            animate={reduce ? { opacity: [0.35, 1, 0.35] } : { y: [0, -3, 0], opacity: [0.45, 1, 0.45] }}
            transition={{ duration: 0.7, repeat: Infinity, ease: "easeInOut", delay: i * 0.12 }}
          />
        ))}
      </BubbleContent>
    </Bubble>
  );
}

function FeedBubble({
  message,
  isLast,
  onDismiss,
}: {
  message: FolioMessage;
  isLast: boolean;
  onDismiss: (id: string) => void;
}) {
  const isError = message.tone === "error";
  const isSuccess = message.tone === "success" || message.tone === "celebrate";
  const isWarning = message.tone === "warning";
  return (
    <Bubble
      variant={BUBBLE_VARIANT[message.tone]}
      className={cn(
        "group/bubble max-w-full",
        isSuccess && SUCCESS_BUBBLE,
        isWarning && WARNING_BUBBLE,
        isError && ERROR_BUBBLE,
      )}
      role={isError ? "alert" : undefined}
    >
      <BubbleContent
        className={cn(
          "pr-7 shadow-md",
          !isSuccess && !isWarning && !isError && "border-border/60",
          isLast && "rounded-bl-sm",
          isError && "border-destructive/25",
        )}
      >
        <p className={cn(message.tone === "celebrate" && "font-medium")}>{message.text}</p>
        {message.detail && <Detail text={message.detail} />}
        {message.actions && message.actions.length > 0 && (
          <div className="mt-1.5 flex flex-wrap gap-1.5">
            {message.actions.map((action) => (
              <Button
                key={action.label}
                size="xs"
                variant={isError ? "destructive" : "outline"}
                className={cn(
                  "rounded-full",
                  isSuccess &&
                    "border-success-border bg-background/85 text-foreground hover:bg-background dark:bg-background/45 dark:hover:bg-background/70",
                )}
                onClick={() => {
                  action.onSelect();
                  onDismiss(message.id);
                }}
              >
                {action.label}
              </Button>
            ))}
          </div>
        )}
      </BubbleContent>
      <AnimateIcon animateOnHover asChild>
        <button
          type="button"
          aria-label="Dispensar mensagem"
          onClick={() => onDismiss(message.id)}
          className={cn(
            "absolute top-1.5 right-1.5 grid size-5 place-items-center rounded-full transition-[opacity,color,background-color] outline-none focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-ring/50",
            isError
              ? "text-destructive/70 opacity-100 hover:bg-destructive/10 hover:text-destructive"
              : isSuccess
                ? "text-success-foreground/75 opacity-0 group-hover/bubble:opacity-100 hover:bg-success-foreground/10 hover:text-success-foreground"
                : "text-muted-foreground opacity-0 group-hover/bubble:opacity-100 hover:bg-foreground/10 hover:text-foreground",
          )}
        >
          <X className="size-3" />
        </button>
      </AnimateIcon>
    </Bubble>
  );
}

/** Technical detail: a muted mono line, clamped; click to read it whole. */
function Detail({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  const long = text.length > 70 || text.includes("\n");
  if (!long) return <p className="mt-0.5 font-mono text-[11px] leading-snug break-all opacity-70">{text}</p>;
  return (
    <button
      type="button"
      onClick={() => setOpen((o) => !o)}
      aria-expanded={open}
      title={open ? "Mostrar menos" : "Mostrar tudo"}
      className={cn(
        "mt-0.5 block w-full rounded-sm text-left font-mono text-[11px] leading-snug break-all whitespace-pre-wrap opacity-70 outline-none hover:opacity-100 focus-visible:ring-2 focus-visible:ring-ring/50",
        !open && "line-clamp-2",
      )}
    >
      {text}
    </button>
  );
}

/* ------------------------------------------------------------------------ */
/* Collapsed                                                                 */
/* ------------------------------------------------------------------------ */

/** The feed out of the way: one line beside the mascot, or only a count on it. */
function TuckedFeed({
  badge,
  text,
  announce,
  count,
  hasError,
  onExpand,
  ref,
}: {
  badge: boolean;
  text: string;
  announce: boolean;
  count: number;
  hasError: boolean;
  onExpand: () => void;
  ref?: Ref<HTMLDivElement>;
}) {
  const pop = useTempoTransition(spring.pop);
  const leave = useTempoTransition(motionTransition.dismiss);
  const isPresent = useIsPresent();
  const label = `Mostrar mensagens do Folio${count > 0 ? ` (${count})` : ""}`;

  return (
    <motion.div
      ref={ref}
      className={cn(
        "pointer-events-none absolute z-40 flex justify-end",
        badge ? "right-11 bottom-11" : "right-[4.5rem] bottom-[1.375rem] left-4",
      )}
      style={{ originX: 1, originY: 1 }}
      initial={{ opacity: 0, scale: scale.tooltip }}
      animate={{ opacity: 1, scale: 1, transition: pop }}
      exit={{ opacity: 0, scale: scale.tooltip, transition: leave }}
    >
      {announce ? (
        <span className="sr-only" role={hasError ? "alert" : "status"}>
          {text}
        </span>
      ) : null}
      <button
        type="button"
        aria-label={label}
        title={badge ? text : undefined}
        data-testid="folio-feed-tucked"
        onClick={onExpand}
        className={cn(
          isPresent && "pointer-events-auto",
          "inline-flex items-center gap-2 rounded-full border text-xs font-medium shadow-md outline-none focus-visible:ring-3 focus-visible:ring-ring/50",
          badge ? "border-transparent" : "h-9 max-w-64 bg-background px-3 text-foreground hover:bg-muted",
          !badge && hasError && "border-destructive/50",
        )}
      >
        {badge ? null : <span className="truncate">{text}</span>}
        <AnimatePresence>
          {count > 0 && (badge || count > 1 || !announce) ? (
            <UnreadBadge count={count} alert={hasError} />
          ) : null}
        </AnimatePresence>
      </button>
    </motion.div>
  );
}

/** Count badge: pops in, bumps when it grows, digits roll. */
function UnreadBadge({ count, alert }: { count: number; alert: boolean }) {
  const [scope, animate] = useAnimate<HTMLSpanElement>();
  const reduce = useShouldReduceMotion();
  const bump = useTempoTransition(spring.bounce);
  const pop = useTempoTransition(spring.pop);
  const popOut = useTempoTransition(motionTransition.popOut);
  const previous = useRef(count);

  useEffect(() => {
    const grew = count > previous.current;
    previous.current = count;
    if (grew && !reduce) animate(scope.current, { scale: [1.15, 1] }, bump);
  }, [count, reduce, animate, scope, bump]);

  return (
    <motion.span
      ref={scope}
      aria-hidden="true"
      className={cn(
        "inline-flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[10px] font-semibold tabular-nums",
        alert ? "bg-destructive text-white" : "bg-primary text-primary-foreground",
      )}
      initial={{ opacity: 0, scale: scale.icon }}
      animate={{ opacity: 1, scale: 1, transition: pop }}
      exit={{ opacity: 0, scale: scale.icon, transition: popOut }}
    >
      <SlidingNumber number={count} />
    </motion.span>
  );
}
