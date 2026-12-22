import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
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
  ArrowDownAZ,
  ArrowUpDown,
  ChevronDown,
  ChevronUp,
  CircleAlert,
  FileText,
  GripVertical,
  LoaderCircle,
  Lock,
  LockOpen,
  Trash2,
  X as XIcon,
} from "lucide-react";

import { useNavigation } from "@/app/navigation";
import { BrushCleaning } from "@/components/animate-ui/icons/brush-cleaning";
import { Layers } from "@/components/animate-ui/icons/layers";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { copy, formatBytes, formatCount } from "./copy";
import { indexFromPointerY } from "./list";
import { useMerger } from "./merger";
import type { MergeRow } from "./types";

const ROW_HEIGHT = 64;
const ROW_GAP = 6;
const ROW_STRIDE = ROW_HEIGHT + ROW_GAP;
const DRAG_THRESHOLD_PX = 4;
const AUTOSCROLL_EDGE_PX = 56;
const AUTOSCROLL_MAX_SPEED = 24;

type FocusTarget = "handle" | "up" | "down";

interface DragSession {
  pointerId: number;
  row: MergeRow;
  fromIndex: number;
  overIndex: number;
  pointerOffsetY: number;
  left: number;
  width: number;
}

interface PendingDrag {
  pointerId: number;
  row: MergeRow;
  fromIndex: number;
  startY: number;
  pointerOffsetY: number;
  left: number;
  width: number;
}

interface KeyboardGrab {
  id: string;
  originIndex: number;
}

const BURST = Array.from({ length: 18 }, (_, i) => {
  const angle = (i / 18) * Math.PI * 2;
  const distance = 56 + (i % 3) * 22;
  return { x: Math.cos(angle) * distance, y: Math.sin(angle) * distance, round: i % 2 === 0 };
});

/** Plays only when `trigger` advances while mounted — never on remount after clearing. */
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

/** Indeterminate sweep bar while muPDF writes the output file. */
function SavingSweep() {
  const reduce = useShouldReduceMotion();
  return (
    <div
      role="progressbar"
      aria-label={copy.progressLabel({ phase: "saving", done: 0, total: 0 }, 0)}
      className="relative h-1.5 w-full overflow-hidden rounded-full bg-muted"
    >
      {reduce ? (
        <span className="block h-full w-full bg-primary/60" />
      ) : (
        <motion.span
          className="block h-full w-1/3 rounded-full bg-gradient-to-r from-transparent via-primary to-transparent"
          initial={{ x: "-100%" }}
          animate={{ x: "300%" }}
          transition={{ duration: 1.3, ease: ease.inOut, repeat: Infinity }}
        />
      )}
    </div>
  );
}

interface MergeListRowProps {
  row: MergeRow;
  index: number;
  total: number;
  locked: boolean;
  isDraggingSource: boolean;
  isKeyboardGrabbed: boolean;
  dropIndicator: "before" | "after" | null;
  widePosition: boolean;
  onHandlePointerDown: (e: ReactPointerEvent<HTMLButtonElement>, row: MergeRow, index: number) => void;
  onHandleKeyDown: (e: KeyboardEvent<HTMLButtonElement>, row: MergeRow, index: number) => void;
  onHandleBlur: (rowId: string) => void;
  onRowKeyDown: (e: KeyboardEvent<HTMLDivElement>, row: MergeRow, index: number) => void;
  onMoveButton: (row: MergeRow, index: number, delta: -1 | 1, target: FocusTarget) => void;
  onRemove: (row: MergeRow, index: number) => void;
  onUnlock: (path: string) => void;
}

const MergeListRow = memo(function MergeListRow({
  row,
  index,
  total,
  locked,
  isDraggingSource,
  isKeyboardGrabbed,
  dropIndicator,
  widePosition,
  onHandlePointerDown,
  onHandleKeyDown,
  onHandleBlur,
  onRowKeyDown,
  onMoveButton,
  onRemove,
  onUnlock,
}: MergeListRowProps) {
  const canMoveUp = !locked && index > 0;
  const canMoveDown = !locked && index < total - 1;
  const positionLabel = formatCount(index + 1);

  const pagesText = row.pages !== null ? copy.pageCount(row.pages) : null;
  const bytesText = row.bytes !== null ? formatBytes(row.bytes) : null;
  const metaCompact = [row.folder || null, pagesText, bytesText].filter(Boolean).join(" · ");

  return (
    <div
      data-row-id={row.id}
      data-row-index={index}
      data-problem={row.problem ?? undefined}
      onKeyDown={(e) => onRowKeyDown(e, row, index)}
      className={cn(
        "relative flex h-16 items-center gap-2 rounded-xl border bg-card px-2.5 transition-colors sm:gap-2.5 sm:px-3",
        !locked && "hover:bg-accent/40",
        row.problem && "border-destructive/35 bg-destructive/[0.03]",
        isDraggingSource && "border-dashed border-primary/50 opacity-40",
        isKeyboardGrabbed && "border-primary bg-primary/[0.06] ring-2 ring-primary/30",
        locked && "opacity-80",
      )}
    >
      {dropIndicator === "before" && (
        <span
          aria-hidden
          data-drop-indicator="before"
          className={cn(
            "pointer-events-none absolute right-2.5 left-2.5 z-10 h-0.5 rounded-full bg-primary",
            index === 0 ? "top-0.5" : "-top-1",
          )}
        />
      )}
      {dropIndicator === "after" && (
        <span
          aria-hidden
          data-drop-indicator="after"
          className={cn(
            "pointer-events-none absolute right-2.5 left-2.5 z-10 h-0.5 rounded-full bg-primary",
            index === total - 1 ? "bottom-0.5" : "-bottom-1",
          )}
        />
      )}

      {/* Drag & keyboard reorder handle */}
      <button
        type="button"
        data-row-control="handle"
        disabled={locked}
        aria-label={copy.aria.dragHandle(row.fileName)}
        aria-pressed={isKeyboardGrabbed}
        onPointerDown={(e) => onHandlePointerDown(e, row, index)}
        onKeyDown={(e) => onHandleKeyDown(e, row, index)}
        onBlur={() => onHandleBlur(row.id)}
        className={cn(
          "grid size-7 shrink-0 touch-none place-items-center rounded-md text-muted-foreground transition-colors outline-none",
          "focus-visible:bg-primary/12 focus-visible:text-primary focus-visible:ring-2 focus-visible:ring-ring/60",
          locked
            ? "cursor-not-allowed opacity-40"
            : "cursor-grab hover:bg-muted hover:text-foreground active:cursor-grabbing",
          isKeyboardGrabbed && "bg-primary/15 text-primary",
        )}
      >
        <GripVertical className="size-4" aria-hidden />
      </button>

      {/* 1-based position */}
      <span
        aria-hidden
        className={cn(
          "shrink-0 text-right text-xs font-medium text-muted-foreground tabular-nums select-none",
          widePosition ? "w-10" : "w-6",
        )}
      >
        {positionLabel}
      </span>

      {/* Status / file icon */}
      <span
        aria-hidden
        className={cn(
          "hidden size-8 shrink-0 place-items-center rounded-lg sm:grid",
          row.problem
            ? "bg-destructive/12 text-destructive"
            : row.inspecting
              ? "bg-primary/10 text-primary"
              : "bg-muted text-muted-foreground",
        )}
      >
        {row.problem === "encrypted" ? (
          <Lock className="size-4" />
        ) : row.problem ? (
          <CircleAlert className="size-4" />
        ) : row.inspecting ? (
          <LoaderCircle className="size-4 animate-spin motion-reduce:animate-none" />
        ) : (
          <FileText className="size-4" />
        )}
      </span>

      {/* Name & folder / compact metadata */}
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium" title={row.path}>
          {row.fileName}
        </div>
        <div className="flex items-center gap-1.5 truncate text-xs text-muted-foreground" title={row.path}>
          {row.problem ? (
            <>
              <span className="font-medium text-destructive sm:hidden">
                {copy.problemLabel[row.problem]}
              </span>
              {row.folder && (
                <span className="truncate">
                  <span className="sm:hidden">· </span>
                  {row.folder}
                </span>
              )}
            </>
          ) : row.inspecting ? (
            <span className="truncate">
              <span className="sm:hidden">{copy.inspectingRow}{row.folder ? " · " : ""}</span>
              {row.folder || copy.inspectingRow}
            </span>
          ) : (
            <>
              <span className="hidden truncate sm:inline">{row.folder || "—"}</span>
              <span className="truncate sm:hidden">{metaCompact || "—"}</span>
            </>
          )}
        </div>
      </div>

      {/* Desktop metadata / status pill */}
      <div className="hidden shrink-0 items-center gap-2 sm:flex">
        {row.problem ? (
          <>
            <span className="inline-flex h-6 items-center gap-1 rounded-full bg-destructive/12 px-2.5 text-xs font-medium whitespace-nowrap text-destructive">
              {row.problem === "encrypted" ? (
                <Lock className="size-3" aria-hidden />
              ) : (
                <CircleAlert className="size-3" aria-hidden />
              )}
              {copy.problemLabel[row.problem]}
            </span>
            {row.problem === "encrypted" ? (
              <Button
                type="button"
                variant="outline"
                size="xs"
                disabled={locked}
                data-row-control="unlock"
                onClick={() => onUnlock(row.path)}
              >
                <LockOpen className="size-3" aria-hidden />
                Desbloquear
              </Button>
            ) : null}
          </>
        ) : row.inspecting ? (
          <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
            <LoaderCircle className="size-3 animate-spin motion-reduce:animate-none" aria-hidden />
            {copy.inspectingRow}
          </span>
        ) : (
          <div className="flex items-center gap-2 text-xs text-muted-foreground tabular-nums">
            {pagesText && <span>{pagesText}</span>}
            {pagesText && bytesText && <span aria-hidden>·</span>}
            {bytesText && <span className="min-w-16 text-right">{bytesText}</span>}
          </div>
        )}
      </div>

      {/* Row action buttons */}
      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          data-row-control="up"
          disabled={!canMoveUp}
          aria-label={copy.aria.moveUp(row.fileName)}
          className="text-muted-foreground hover:text-foreground"
          onClick={() => onMoveButton(row, index, -1, "up")}
        >
          <ChevronUp className="size-4" />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          data-row-control="down"
          disabled={!canMoveDown}
          aria-label={copy.aria.moveDown(row.fileName)}
          className="text-muted-foreground hover:text-foreground"
          onClick={() => onMoveButton(row, index, 1, "down")}
        >
          <ChevronDown className="size-4" />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          data-row-control="remove"
          disabled={locked}
          aria-label={copy.aria.remove(row.fileName)}
          className="text-muted-foreground hover:bg-destructive/10 hover:text-destructive"
          onClick={() => onRemove(row, index)}
        >
          <XIcon className="size-4" />
        </Button>
      </div>
    </div>
  );
});

export function MergeList({ onListEmptied }: { onListEmptied: () => void }) {
  const {
    rows,
    stats,
    isExpanding,
    isMerging,
    isCancelling,
    progress,
    celebration,
    move,
    remove,
    removeProblems,
    sortByName,
    reverse,
    clear,
    markFocusLeftStartButton,
    startMerge,
    cancel,
  } = useMerger();
  const { playSound } = useFolio();
  const { openTool } = useNavigation();

  const handleUnlock = useCallback(
    (path: string) => {
      playSound("click");
      openTool("unlock-pdf", [path]);
    },
    [openTool, playSound],
  );

  const fade = useTempoTransition(transition.fade);
  const enter = useTempoTransition(spring.entrance);

  const scrollRef = useRef<HTMLDivElement>(null);
  const ghostRef = useRef<HTMLDivElement>(null);
  const listHeadingRef = useRef<HTMLHeadingElement>(null);
  const footerRef = useRef<HTMLDivElement>(null);
  const mergeButtonRef = useRef<HTMLButtonElement>(null);
  const cancelButtonRef = useRef<HTMLButtonElement>(null);
  const removeProblemsButtonRef = useRef<HTMLButtonElement>(null);
  const focusInFooterRef = useRef(false);
  const prevMergingRef = useRef(isMerging);

  const rowsRef = useRef(rows);
  rowsRef.current = rows;

  const [drag, setDrag] = useState<DragSession | null>(null);
  const dragRef = useRef<DragSession | null>(null);
  dragRef.current = drag;

  const pendingDragRef = useRef<PendingDrag | null>(null);
  const pointerYRef = useRef(0);

  const [keyboardGrab, setKeyboardGrab] = useState<KeyboardGrab | null>(null);
  const keyboardGrabRef = useRef<KeyboardGrab | null>(null);
  keyboardGrabRef.current = keyboardGrab;
  const refocusingRef = useRef(false);

  const [announcement, setAnnouncement] = useState("");
  const announceSeq = useRef(0);

  const announce = useCallback((text: string) => {
    announceSeq.current += 1;
    // Append invisible toggle when the exact same message repeats so screen readers speak it.
    setAnnouncement(announceSeq.current % 2 === 0 ? text : `${text}\u200B`);
  }, []);

  // Cancel any in-flight drag or keyboard grab if a merge starts.
  useEffect(() => {
    if (isMerging) {
      pendingDragRef.current = null;
      setDrag(null);
      setKeyboardGrab(null);
    }
  }, [isMerging]);

  // Clear footer focus tracking when the user clicks non-focusable background outside the footer.
  useEffect(() => {
    const onPointerDown = (e: PointerEvent) => {
      if (footerRef.current && !footerRef.current.contains(e.target as Node | null)) {
        focusInFooterRef.current = false;
        markFocusLeftStartButton();
      }
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => window.removeEventListener("pointerdown", onPointerDown, true);
  }, [markFocusLeftStartButton]);

  // Keep focus in the footer across Mesclar <-> Cancelar transitions when focus was already there.
  useEffect(() => {
    const prev = prevMergingRef.current;
    prevMergingRef.current = isMerging;
    if (prev === isMerging || !focusInFooterRef.current) return;

    if (isMerging) {
      cancelButtonRef.current?.focus();
    } else if (mergeButtonRef.current && !mergeButtonRef.current.disabled) {
      mergeButtonRef.current.focus();
    } else if (removeProblemsButtonRef.current) {
      focusInFooterRef.current = false;
      removeProblemsButtonRef.current.focus();
    } else {
      focusInFooterRef.current = false;
      listHeadingRef.current?.focus();
    }
  }, [isMerging]);

  const getScrollElement = useCallback(() => scrollRef.current, []);
  const estimateSize = useCallback(() => ROW_STRIDE, []);
  const getItemKey = useCallback((index: number) => rows[index]?.id ?? index, [rows]);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement,
    estimateSize,
    overscan: 8,
    getItemKey,
  });

  const virtualItems = virtualizer.getVirtualItems();

  // End a keyboard grab if its row unmounts (e.g. user wheel-scrolled away) or loses focus.
  useEffect(() => {
    if (!keyboardGrab || refocusingRef.current) return;
    const container = scrollRef.current;
    const handleEl = container?.querySelector<HTMLButtonElement>(
      `[data-row-id="${CSS.escape(keyboardGrab.id)}"] [data-row-control="handle"]`,
    );
    if (!handleEl || document.activeElement !== handleEl) {
      setKeyboardGrab(null);
    }
  }, [keyboardGrab, virtualItems]);

  // Restore focus to a moved row, waiting a few animation frames if virtual scrolling needs to mount it.
  const pendingFocusRef = useRef<{ id: string; control: FocusTarget; attempts: number } | null>(null);

  const focusRowControl = useCallback(
    (id: string, control: FocusTarget, targetIndex: number) => {
      refocusingRef.current = true;
      virtualizer.scrollToIndex(targetIndex, { align: "auto" });
      pendingFocusRef.current = { id, control, attempts: 0 };

      const tryFocus = () => {
        const req = pendingFocusRef.current;
        if (!req || req.id !== id) return;
        const container = scrollRef.current;
        const rowEl = container?.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(id)}"]`);
        if (rowEl) {
          const preferred = rowEl.querySelector<HTMLButtonElement>(`[data-row-control="${req.control}"]`);
          const fallback = rowEl.querySelector<HTMLButtonElement>(`[data-row-control="handle"]`);
          const target = preferred && !preferred.disabled ? preferred : fallback;
          if (target && !target.disabled) {
            target.focus({ preventScroll: true });
            pendingFocusRef.current = null;
            refocusingRef.current = false;
            return;
          }
        }
        req.attempts += 1;
        if (req.attempts < 8) {
          requestAnimationFrame(tryFocus);
        } else {
          pendingFocusRef.current = null;
          refocusingRef.current = false;
        }
      };

      requestAnimationFrame(tryFocus);
    },
    [virtualizer],
  );

  const commitKeyboardMove = useCallback(
    (row: MergeRow, fromIndex: number, toIndex: number, focusTarget: FocusTarget) => {
      const total = rowsRef.current.length;
      const clamped = Math.max(0, Math.min(total - 1, toIndex));
      if (clamped === fromIndex) return;
      move(fromIndex, clamped);
      playSound("click");
      announce(copy.aria.moved(row.fileName, clamped + 1, total));
      focusRowControl(row.id, focusTarget, clamped);
    },
    [announce, focusRowControl, move, playSound],
  );

  // Pointer drag + clamped viewport index + edge auto-scroll loop.
  const computeOverIndex = useCallback((clientY: number): number => {
    const scrollEl = scrollRef.current;
    const count = rowsRef.current.length;
    if (!scrollEl || count <= 1) return 0;
    const rect = scrollEl.getBoundingClientRect();
    return indexFromPointerY(clientY, rect.top, rect.bottom, scrollEl.scrollTop, ROW_STRIDE, count);
  }, []);

  useEffect(() => {
    const updateGhostPosition = (clientY: number, offsetY: number) => {
      if (ghostRef.current) {
        ghostRef.current.style.transform = `translate3d(0, ${Math.round(clientY - offsetY)}px, 0)`;
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      const pending = pendingDragRef.current;
      if (pending) {
        if (e.pointerId !== pending.pointerId) return;
        pointerYRef.current = e.clientY;
        if (Math.abs(e.clientY - pending.startY) < DRAG_THRESHOLD_PX) return;
        pendingDragRef.current = null;
        setKeyboardGrab(null);
        const session: DragSession = {
          pointerId: pending.pointerId,
          row: pending.row,
          fromIndex: pending.fromIndex,
          overIndex: computeOverIndex(e.clientY),
          pointerOffsetY: pending.pointerOffsetY,
          left: pending.left,
          width: pending.width,
        };
        dragRef.current = session;
        setDrag(session);
        requestAnimationFrame(() => updateGhostPosition(e.clientY, session.pointerOffsetY));
        return;
      }

      const active = dragRef.current;
      if (!active || e.pointerId !== active.pointerId) return;
      pointerYRef.current = e.clientY;
      updateGhostPosition(e.clientY, active.pointerOffsetY);
      const nextOver = computeOverIndex(e.clientY);
      if (nextOver !== active.overIndex) {
        const updated = { ...active, overIndex: nextOver };
        dragRef.current = updated;
        setDrag(updated);
      }
    };

    const finishDrag = (commit: boolean, pointerId?: number) => {
      const pending = pendingDragRef.current;
      if (pending && (pointerId === undefined || pending.pointerId === pointerId)) {
        pendingDragRef.current = null;
      }
      const active = dragRef.current;
      if (!active) return;
      if (pointerId !== undefined && active.pointerId !== pointerId) return;
      dragRef.current = null;
      setDrag(null);
      if (commit && active.fromIndex !== active.overIndex) {
        move(active.fromIndex, active.overIndex);
        playSound("click");
        announce(copy.aria.moved(active.row.fileName, active.overIndex + 1, rowsRef.current.length));
      }
    };

    const onPointerUp = (e: PointerEvent) => finishDrag(true, e.pointerId);
    const onPointerCancel = (e: PointerEvent) => finishDrag(false, e.pointerId);
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape" && (dragRef.current || pendingDragRef.current)) {
        e.preventDefault();
        finishDrag(false);
      }
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerCancel);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerCancel);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [announce, computeOverIndex, move, playSound]);

  const isDraggingRow = drag !== null;

  // Auto-scroll the virtualized container while pointer-dragging near its top or bottom edge.
  useEffect(() => {
    if (!isDraggingRow) return;
    let frame = 0;

    const tick = () => {
      const scrollEl = scrollRef.current;
      const active = dragRef.current;
      if (!scrollEl || !active) return;

      const rect = scrollEl.getBoundingClientRect();
      const y = pointerYRef.current;
      let delta = 0;

      if (y < rect.top + AUTOSCROLL_EDGE_PX && scrollEl.scrollTop > 0) {
        const ratio = Math.min(1.5, (rect.top + AUTOSCROLL_EDGE_PX - y) / AUTOSCROLL_EDGE_PX);
        delta = -Math.max(2, Math.round(ratio * AUTOSCROLL_MAX_SPEED));
      } else if (
        y > rect.bottom - AUTOSCROLL_EDGE_PX &&
        scrollEl.scrollTop < scrollEl.scrollHeight - scrollEl.clientHeight
      ) {
        const ratio = Math.min(1.5, (y - (rect.bottom - AUTOSCROLL_EDGE_PX)) / AUTOSCROLL_EDGE_PX);
        delta = Math.max(2, Math.round(ratio * AUTOSCROLL_MAX_SPEED));
      }

      if (delta !== 0) {
        scrollEl.scrollTop += delta;
        const nextOver = computeOverIndex(y);
        if (nextOver !== active.overIndex) {
          const updated = { ...active, overIndex: nextOver };
          dragRef.current = updated;
          setDrag(updated);
        }
      }

      frame = requestAnimationFrame(tick);
    };

    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [computeOverIndex, isDraggingRow]);

  const handleHandlePointerDown = useCallback(
    (e: ReactPointerEvent<HTMLButtonElement>, row: MergeRow, index: number) => {
      if (isMerging || e.button !== 0 || rowsRef.current.length < 2) return;
      if (dragRef.current || pendingDragRef.current) return;
      const rowEl = e.currentTarget.closest<HTMLElement>("[data-row-id]");
      const rect = rowEl?.getBoundingClientRect();
      if (!rect) return;
      pointerYRef.current = e.clientY;
      pendingDragRef.current = {
        pointerId: e.pointerId,
        row,
        fromIndex: index,
        startY: e.clientY,
        pointerOffsetY: e.clientY - rect.top,
        left: rect.left,
        width: rect.width,
      };
    },
    [isMerging],
  );

  const handleHandleBlur = useCallback((rowId: string) => {
    if (refocusingRef.current) return;
    if (keyboardGrabRef.current?.id === rowId) {
      setKeyboardGrab(null);
    }
  }, []);

  const handleHandleKeyDown = useCallback(
    (e: KeyboardEvent<HTMLButtonElement>, row: MergeRow, index: number) => {
      if (isMerging || e.altKey) return;
      const grabbed = keyboardGrab?.id === row.id;

      if (e.key === " " || e.key === "Enter") {
        e.preventDefault();
        e.stopPropagation();
        if (grabbed) {
          setKeyboardGrab(null);
          playSound("click");
          announce(copy.aria.dropped(row.fileName, index + 1, rowsRef.current.length));
        } else if (rowsRef.current.length >= 2) {
          setKeyboardGrab({ id: row.id, originIndex: index });
          playSound("click");
          announce(copy.aria.grabbed(row.fileName, index + 1, rowsRef.current.length));
        }
        return;
      }

      if (!grabbed) return;

      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        const origin = Math.max(0, Math.min(rowsRef.current.length - 1, keyboardGrab.originIndex));
        setKeyboardGrab(null);
        if (origin !== index) {
          move(index, origin);
          focusRowControl(row.id, "handle", origin);
        }
        announce(copy.aria.cancelledReorder(row.fileName, origin + 1));
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        e.stopPropagation();
        commitKeyboardMove(row, index, index - 1, "handle");
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        e.stopPropagation();
        commitKeyboardMove(row, index, index + 1, "handle");
      } else if (e.key === "PageUp") {
        e.preventDefault();
        e.stopPropagation();
        commitKeyboardMove(row, index, index - 10, "handle");
      } else if (e.key === "PageDown") {
        e.preventDefault();
        e.stopPropagation();
        commitKeyboardMove(row, index, index + 10, "handle");
      } else if (e.key === "Home") {
        e.preventDefault();
        e.stopPropagation();
        commitKeyboardMove(row, index, 0, "handle");
      } else if (e.key === "End") {
        e.preventDefault();
        e.stopPropagation();
        commitKeyboardMove(row, index, rowsRef.current.length - 1, "handle");
      }
    },
    [announce, commitKeyboardMove, focusRowControl, isMerging, keyboardGrab, move, playSound],
  );

  const handleRowKeyDown = useCallback(
    (e: KeyboardEvent<HTMLDivElement>, row: MergeRow, index: number) => {
      if (isMerging || !e.altKey) return;
      if (e.key === "ArrowUp") {
        e.preventDefault();
        commitKeyboardMove(row, index, index - 1, "handle");
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        commitKeyboardMove(row, index, index + 1, "handle");
      } else if (e.key === "Home") {
        e.preventDefault();
        commitKeyboardMove(row, index, 0, "handle");
      } else if (e.key === "End") {
        e.preventDefault();
        commitKeyboardMove(row, index, rowsRef.current.length - 1, "handle");
      }
    },
    [commitKeyboardMove, isMerging],
  );

  const handleMoveButton = useCallback(
    (row: MergeRow, index: number, delta: -1 | 1, target: FocusTarget) => {
      if (isMerging) return;
      commitKeyboardMove(row, index, index + delta, target);
    },
    [commitKeyboardMove, isMerging],
  );

  const handleRemove = useCallback(
    (row: MergeRow, index: number) => {
      if (isMerging) return;
      setKeyboardGrab(null);
      const current = rowsRef.current;
      const nextSibling = current[index + 1] ?? current[index - 1];
      remove(row.id);
      playSound("click");
      announce(copy.aria.removedRow(row.fileName));
      if (nextSibling) {
        focusRowControl(nextSibling.id, "handle", Math.min(index, current.length - 2));
      } else {
        onListEmptied();
      }
    },
    [announce, focusRowControl, isMerging, onListEmptied, playSound, remove],
  );

  const handleRemoveProblems = useCallback(() => {
    if (isMerging) return;
    setKeyboardGrab(null);
    const remaining = rowsRef.current.filter((row) => row.problem === null);
    const removed = removeProblems();
    if (removed > 0) {
      playSound("click");
      announce(copy.aria.removedProblems(removed));
      if (remaining.length > 0) {
        focusRowControl(remaining[0].id, "handle", 0);
      } else {
        onListEmptied();
      }
    }
  }, [announce, focusRowControl, isMerging, onListEmptied, playSound, removeProblems]);

  const handleSortByName = useCallback(() => {
    setKeyboardGrab(null);
    sortByName();
    playSound("click");
    announce(copy.aria.sortedByName);
  }, [announce, playSound, sortByName]);

  const handleReverse = useCallback(() => {
    setKeyboardGrab(null);
    reverse();
    playSound("click");
    announce(copy.aria.reversedOrder);
  }, [announce, playSound, reverse]);

  const handleClear = useCallback(() => {
    setKeyboardGrab(null);
    clear();
    playSound("click");
    onListEmptied();
  }, [clear, onListEmptied, playSound]);

  const widePosition = rows.length >= 1000;
  const hasDeterminateProgress =
    progress !== null &&
    progress.total > 0 &&
    (progress.phase === "reading" || progress.done > 0);
  const progressPercent = hasDeterminateProgress
    ? Math.min(100, Math.round((progress.done / progress.total) * 100))
    : 0;

  return (
    <>
      <p className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {announcement}
      </p>

      <motion.section
        aria-label={copy.listTitle}
        initial={{ opacity: 0, y: 12 }}
        animate={{ opacity: 1, y: 0, transition: { ...enter, opacity: fade } }}
        className="flex flex-col gap-3"
      >
        {/* List header & bulk actions */}
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 px-1">
          <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-0.5">
            <h2
              ref={listHeadingRef}
              tabIndex={-1}
              className="relative rounded-sm font-heading text-lg font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring/60"
            >
              {copy.listTitle}
              <Celebration trigger={celebration} />
            </h2>
            <span className="text-sm text-muted-foreground tabular-nums">
              {copy.fileCount(stats.total)}
              {isExpanding
                ? ` · ${copy.expanding.toLowerCase()}`
                : stats.inspecting > 0 && ` · ${copy.inspectingCount(stats.inspecting)}`}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-1">
            {rows.length >= 2 && (
              <>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-7 px-2 text-xs"
                  disabled={isMerging}
                  onClick={handleSortByName}
                >
                  <ArrowDownAZ className="size-3.5" />
                  {copy.sortByName}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-7 px-2 text-xs"
                  disabled={isMerging}
                  onClick={handleReverse}
                >
                  <ArrowUpDown className="size-3.5" />
                  {copy.reverseOrder}
                </Button>
              </>
            )}

            <AnimateIcon animateOnHover asChild>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-xs"
                disabled={isMerging}
                onClick={handleClear}
              >
                <BrushCleaning />
                {copy.clearList}
              </Button>
            </AnimateIcon>
          </div>
        </div>

        {/* Problem strip: lets the user clear every broken/encrypted PDF in one click */}
        <AnimatePresence initial={false}>
          {stats.problems > 0 && !isMerging && (
            <motion.div
              initial={{ opacity: 0, y: -4 }}
              animate={{ opacity: 1, y: 0, transition: fade }}
              exit={{ opacity: 0, y: -4, transition: fade }}
              role="status"
              className="flex flex-wrap items-center justify-between gap-2.5 rounded-xl border border-destructive/30 bg-destructive/8 px-3.5 py-2.5 text-sm"
            >
              <div className="flex min-w-0 items-center gap-2 text-destructive">
                <CircleAlert className="size-4 shrink-0" aria-hidden />
                <span className="font-medium">{copy.problemCount(stats.problems)}</span>
              </div>
              <Button
                ref={removeProblemsButtonRef}
                type="button"
                variant="outline"
                size="sm"
                className="h-7 border-destructive/30 bg-background/90 text-xs text-destructive hover:border-destructive/45 hover:bg-destructive/10 hover:text-destructive dark:border-destructive/40 dark:bg-background/60"
                onClick={handleRemoveProblems}
              >
                <Trash2 className="size-3.5" />
                {copy.removeProblems}
              </Button>
            </motion.div>
          )}
        </AnimatePresence>

        {/* Bounded virtualized scroll list */}
        <div
          ref={scrollRef}
          data-testid="merge-list-scroll"
          aria-busy={isMerging}
          className="max-h-[min(42vh,340px)] overflow-y-auto overscroll-contain rounded-xl"
        >
          <div
            role="list"
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualItems.map((virtualItem) => {
              const row = rows[virtualItem.index];
              if (!row) return null;
              const isDraggingSource = drag?.row.id === row.id;
              let dropIndicator: "before" | "after" | null = null;
              if (drag && drag.overIndex === virtualItem.index && drag.fromIndex !== drag.overIndex) {
                dropIndicator = drag.overIndex < drag.fromIndex ? "before" : "after";
              }
              return (
                <div
                  key={virtualItem.key}
                  role="listitem"
                  aria-setsize={rows.length}
                  aria-posinset={virtualItem.index + 1}
                  data-index={virtualItem.index}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    height: `${ROW_STRIDE}px`,
                    transform: `translateY(${virtualItem.start}px)`,
                  }}
                  className="pb-1.5"
                >
                  <MergeListRow
                    row={row}
                    index={virtualItem.index}
                    total={rows.length}
                    locked={isMerging}
                    isDraggingSource={isDraggingSource}
                    isKeyboardGrabbed={keyboardGrab?.id === row.id}
                    dropIndicator={dropIndicator}
                    widePosition={widePosition}
                    onHandlePointerDown={handleHandlePointerDown}
                    onHandleKeyDown={handleHandleKeyDown}
                    onHandleBlur={handleHandleBlur}
                    onRowKeyDown={handleRowKeyDown}
                    onMoveButton={handleMoveButton}
                    onRemove={handleRemove}
                    onUnlock={handleUnlock}
                  />
                </div>
              );
            })}
          </div>
        </div>

        {/* Portaled drag ghost so page filter:blur(0px) never offsets fixed coordinates */}
        {drag &&
          createPortal(
            <div
              ref={ghostRef}
              data-testid="merge-drag-ghost"
              aria-hidden
              style={{
                position: "fixed",
                top: 0,
                left: `${drag.left}px`,
                width: `${drag.width}px`,
                transform: `translate3d(0, ${Math.round(pointerYRef.current - drag.pointerOffsetY)}px, 0)`,
              }}
              className="pointer-events-none z-50 flex h-16 items-center gap-2.5 rounded-xl border border-primary/50 bg-card px-3 text-card-foreground shadow-lg ring-2 ring-primary/25"
            >
              <GripVertical className="size-4 shrink-0 text-primary" />
              <span className="text-xs font-medium text-primary tabular-nums">
                {formatCount(drag.overIndex + 1)}
              </span>
              <span className="min-w-0 flex-1 truncate text-sm font-medium">{drag.row.fileName}</span>
              {drag.row.pages !== null && (
                <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                  {copy.pageCount(drag.row.pages)}
                </span>
              )}
            </div>,
            document.body,
          )}

        {/* Footer: totals + blocking explanation + primary action OR live progress & cancel */}
        <div
          ref={footerRef}
          data-testid="merge-footer"
          onFocus={() => {
            focusInFooterRef.current = true;
          }}
          onBlur={(e) => {
            const next = e.relatedTarget as Node | null;
            if (next !== null && !e.currentTarget.contains(next)) {
              focusInFooterRef.current = false;
              markFocusLeftStartButton();
            }
          }}
          className="rounded-xl border bg-card p-4 shadow-xs"
        >
          {isMerging ? (
            <div className="flex flex-col gap-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex min-w-0 items-center gap-2.5">
                  <LoaderCircle className="size-4 shrink-0 animate-spin text-primary motion-reduce:animate-none" aria-hidden />
                  <span className="text-sm font-medium">
                    {copy.progressLabel(progress, stats.total)}
                  </span>
                </div>
                <div className="flex items-center gap-3">
                  {hasDeterminateProgress && (
                    <span className="text-xs text-muted-foreground tabular-nums">
                      {progressPercent}%
                    </span>
                  )}
                  <Button
                    ref={cancelButtonRef}
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={isCancelling}
                    onClick={() => {
                      playSound("click");
                      void cancel();
                    }}
                  >
                    {isCancelling ? copy.cancellingButton : copy.cancelButton}
                  </Button>
                </div>
              </div>

              {hasDeterminateProgress ? (
                <Progress
                  value={progressPercent}
                  aria-label={copy.progressLabel(progress, stats.total)}
                  className="h-1.5"
                />
              ) : (
                <SavingSweep />
              )}
            </div>
          ) : (
            <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-sm font-medium tabular-nums">
                  <span>{copy.fileCount(stats.total)}</span>
                  <span className="text-muted-foreground" aria-hidden>·</span>
                  <span>
                    {stats.inspecting > 0 && stats.pages === 0
                      ? copy.inspectingRow
                      : copy.pageCount(stats.pages)}
                  </span>
                  <span className="text-muted-foreground" aria-hidden>·</span>
                  <span className="text-muted-foreground">{formatBytes(stats.bytes)}</span>
                </div>

                <p
                  data-testid="merge-status-hint"
                  className={cn(
                    "text-xs",
                    stats.blockReason === "problems"
                      ? "text-destructive"
                      : "text-muted-foreground",
                  )}
                >
                  {stats.blockReason && stats.blockReason !== "empty"
                    ? copy.blockHint(stats.blockReason, stats, isExpanding)
                    : copy.readyHint}
                </p>
              </div>

              <AnimateIcon animateOnHover asChild>
                <Button
                  ref={mergeButtonRef}
                  type="button"
                  size="lg"
                  className="shrink-0 px-5"
                  disabled={!stats.canMerge}
                  onClick={() => {
                    const startedFromButton =
                      document.activeElement === mergeButtonRef.current || focusInFooterRef.current;
                    playSound("click");
                    void startMerge({ startedFromButton });
                  }}
                >
                  <Layers />
                  {copy.mergeButton}
                </Button>
              </AnimateIcon>
            </div>
          )}
        </div>
      </motion.section>
    </>
  );
}
