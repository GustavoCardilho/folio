import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { AnimateIcon } from "@animate-ui/react/icons";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  CircleAlert,
  CopyPlus,
  FileText,
  GripVertical,
  Redo2,
  RotateCcw,
  RotateCw as RotateCwLucide,
  Trash2,
  Undo2,
} from "lucide-react";

import {
  cancelPdfTool,
  onEditProgress,
  organizePdf,
  pdfInfo,
  pdfViewClose,
  pdfViewOpen,
  pdfViewRender,
  pickSavePdfPath,
  revealFile,
} from "@/api";
import { useIncomingFiles, useNavigation, useNavigationGuard } from "@/app/navigation";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { Hash } from "@/components/animate-ui/icons/hash";
import { LayoutGrid } from "@/components/animate-ui/icons/layout-grid";
import { SuccessCard, type SuccessCardAction, type SuccessCardFact } from "@/components/SuccessCard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Progress } from "@/components/ui/progress";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { usePanel } from "@/panel/panel";
import { copy as mergeCopy, formatBytes, formatCount } from "@/tools/merge-pdf/copy";
import { resolveSavePdfPath, splitPath } from "@/tools/merge-pdf/list";
import {
  formatPdfToolError,
  parsePdfToolError,
  signedInputWarning,
  suggestToolOutputPath,
} from "@/tools/pdf-tool/errors";
import { BoundedLruCache, pageRenderKey, RenderQueue } from "@/tools/pdf-tool/page-cache";
import { PasswordPrompt } from "@/tools/pdf-tool/PasswordPrompt";
import { PdfDropZone, PdfFileBar, usePdfFileDrop } from "@/tools/pdf-tool/PdfFilePicker";
import { PdfToolShell } from "@/tools/pdf-tool/PdfToolShell";
import { SignedWarning } from "@/tools/pdf-tool/SignedWarning";
import type {
  EditProgress,
  EditReport,
  PageSize,
  PdfToolError,
  PdfViewInfo,
} from "@/tools/pdf-tool/types";
import {
  createHistory,
  createInitialItems,
  deleteSelected,
  duplicateSelected,
  isOrganizeDirty,
  moveSelectedBy,
  pushHistory,
  redoHistory,
  reorderSelected,
  rotateSelected,
  toPageEdits,
  undoHistory,
  type OrganizeHistory,
  type OrganizeItem,
} from "./logic";

export const ORGANIZE_TOOL_ID = "organize-pdf";

const THUMB_CACHE_LIMIT = 72;
const THUMB_CONCURRENCY = 2;
const ROW_GAP_PX = 12;
const MIN_COL_WIDTH = 136;
const DRAG_THRESHOLD_PX = 6;

type LoadState =
  | { status: "empty" }
  | { status: "loading"; path: string }
  | { status: "locked"; path: string; error: string | null; submitting: boolean }
  | { status: "error"; path: string; error: PdfToolError }
  | { status: "ready"; info: PdfViewInfo; locked: boolean; signed: boolean };

interface PointerDragState {
  anchorUid: string;
  dragUids: Set<string>;
  startX: number;
  startY: number;
  clientX: number;
  clientY: number;
  active: boolean;
  dropSlot: number | null;
}

/**
 * Organizar PDF: virtualized grid (smooth with 500+ pages) supporting pointer
 * multi-drag (never HTML5 drag), delete, duplicate, rotate, undo/redo, restore,
 * full keyboard control with screen-reader announcements, and unsaved-changes guard.
 */
export function OrganizePdfPage() {
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();

  const [loadState, setLoadState] = useState<LoadState>({ status: "empty" });
  const [isDraggingFile, setIsDraggingFile] = useState(false);
  const [focusDropSeq, setFocusDropSeq] = useState(0);

  const [history, setHistory] = useState<OrganizeHistory>(() => createHistory(0));
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [focusedIndex, setFocusedIndex] = useState<number>(0);
  const [keyboardGrabbed, setKeyboardGrabbed] = useState(false);
  const [announcement, setAnnouncement] = useState("");
  const [confirmDiscard, setConfirmDiscard] = useState<{ action: () => void } | null>(null);

  const [drag, setDrag] = useState<PointerDragState | null>(null);
  const dragRef = useRef<PointerDragState | null>(null);
  dragRef.current = drag;

  const [running, setRunning] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [progress, setProgress] = useState<EditProgress | null>(null);
  const [result, setResult] = useState<EditReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);

  // Virtualized thumbnail rendering state (keyed by original source page so duplicates reuse PNGs).
  const scrollRef = useRef<HTMLDivElement>(null);
  const [containerWidth, setContainerWidth] = useState(720);
  const [urls, setUrls] = useState<Map<number, string>>(() => new Map());

  const cacheRef = useRef<BoundedLruCache<string> | null>(null);
  if (!cacheRef.current) {
    cacheRef.current = new BoundedLruCache<string>(THUMB_CACHE_LIMIT, (_key, url) => {
      URL.revokeObjectURL(url);
    });
  }
  const queueRef = useRef<RenderQueue<string> | null>(null);
  if (!queueRef.current) {
    queueRef.current = new RenderQueue<string>(THUMB_CONCURRENCY);
  }

  const docIdRef = useRef<string | null>(null);
  const passwordRef = useRef<string | null>(null);
  const dupCounterRef = useRef(0);
  const anchorIndexRef = useRef<number | null>(null);
  const runningRef = useRef(false);
  const startedFromButtonRef = useRef(false);
  const itemsRef = useRef<OrganizeItem[]>(history.present);
  itemsRef.current = history.present;

  const announce = useCallback((text: string) => {
    setAnnouncement("");
    requestAnimationFrame(() => setAnnouncement(text));
  }, []);

  const closeActiveDoc = useCallback(() => {
    const id = docIdRef.current;
    docIdRef.current = null;
    if (id) void pdfViewClose(id).catch(() => {});
  }, []);

  const wipeSecret = useCallback(() => {
    passwordRef.current = null;
  }, []);

  const clearThumbs = useCallback(() => {
    queueRef.current!.reset();
    cacheRef.current!.clear();
    setUrls(new Map());
  }, []);

  useEffect(() => {
    return () => {
      closeActiveDoc();
      wipeSecret();
      clearThumbs();
    };
  }, [clearThumbs, closeActiveDoc, wipeSecret]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onEditProgress((ev) => {
      if (!runningRef.current) return;
      setProgress(ev);
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const activeInfo = loadState.status === "ready" ? loadState.info : null;
  const items = history.present;
  const dirty = Boolean(activeInfo && !result && isOrganizeDirty(items, activeInfo.pages.length));

  // Protect against leaving the page with unsaved changes.
  useNavigationGuard(dirty && !running, {
    title: "Descartar alterações não salvas?",
    description:
      "Você mudou a ordem ou editou páginas desse PDF. Se sair agora, essas alterações serão perdidas.",
    stayLabel: "Continuar organizando",
    leaveLabel: "Sair sem salvar",
  });

  const openFileNow = useCallback(
    async (path: string, password: string | null = null, isRetry = false) => {
      if (runningRef.current) return;
      if (isRetry) {
        setLoadState((prev) =>
          prev.status === "locked" ? { ...prev, submitting: true, error: null } : prev,
        );
      } else {
        closeActiveDoc();
        wipeSecret();
        clearThumbs();
        setResult(null);
        setShouldFocusResult(false);
        setSelected(new Set());
        setKeyboardGrabbed(false);
        setFocusedIndex(0);
        anchorIndexRef.current = null;
        setLoadState({ status: "loading", path });
      }

      try {
        const [viewInfo, meta] = await Promise.all([
          pdfViewOpen(path, password),
          pdfInfo(path, password).catch(() => null),
        ]);
        closeActiveDoc();
        clearThumbs();
        docIdRef.current = viewInfo.id;
        passwordRef.current = password;
        setHistory(createHistory(viewInfo.pages.length));
        setLoadState({
          status: "ready",
          info: viewInfo,
          locked: password !== null,
          signed: meta?.signed === true,
        });
      } catch (err) {
        const parsed = parsePdfToolError(err);
        if (parsed.code === "encrypted") {
          setLoadState({ status: "locked", path, error: null, submitting: false });
          return;
        }
        if (parsed.code === "wrong_password") {
          setLoadState({
            status: "locked",
            path,
            error: "Senha incorreta. Tente de novo.",
            submitting: false,
          });
          return;
        }
        setLoadState({ status: "error", path, error: parsed });
      }
    },
    [clearThumbs, closeActiveDoc, wipeSecret],
  );

  const requestGuardedAction = useCallback(
    (action: () => void) => {
      if (dirty && !running) {
        setConfirmDiscard({ action });
      } else {
        action();
      }
    },
    [dirty, running],
  );

  useIncomingFiles(ORGANIZE_TOOL_ID, (files) => {
    if (files[0]) void openFileNow(files[0]);
  });

  usePdfFileDrop(
    (path) => requestGuardedAction(() => void openFileNow(path)),
    setIsDraggingFile,
    running,
  );

  const resetToolNow = useCallback(() => {
    closeActiveDoc();
    wipeSecret();
    clearThumbs();
    setResult(null);
    setShouldFocusResult(false);
    setSelected(new Set());
    setKeyboardGrabbed(false);
    setHistory(createHistory(0));
    setLoadState({ status: "empty" });
    setFocusDropSeq((n) => n + 1);
  }, [clearThumbs, closeActiveDoc, wipeSecret]);

  // Measure grid container width.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => {
      if (el.clientWidth > 0) setContainerWidth(Math.floor(el.clientWidth));
    };
    measure();
    const obs = new ResizeObserver(measure);
    obs.observe(el);
    return () => obs.disconnect();
  }, [loadState.status]);

  const columns = useMemo(() => {
    const inner = Math.max(120, containerWidth - 24);
    return Math.max(2, Math.floor((inner + ROW_GAP_PX) / (MIN_COL_WIDTH + ROW_GAP_PX)));
  }, [containerWidth]);

  const cardWidth = useMemo(() => {
    const inner = Math.max(120, containerWidth - 24);
    return Math.max(100, Math.floor((inner - ROW_GAP_PX * (columns - 1)) / columns));
  }, [containerWidth, columns]);

  const thumbFrameHeight = Math.round(cardWidth * 1.28);
  const rowHeight = thumbFrameHeight + 48 + ROW_GAP_PX;
  const rowCount = Math.ceil(items.length / columns);

  const virtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 2,
  });

  const virtualRows = virtualizer.getVirtualItems();

  // Render visible thumbnails lazily (cached by source page number).
  const docId = activeInfo?.id ?? null;
  const requestSourcePage = useCallback(
    (sourcePage: number, size: PageSize) => {
      if (!docId) return;
      const dpr = typeof window !== "undefined" ? Math.min(window.devicePixelRatio || 1, 2) : 1;
      const maxPt = Math.max(size.width, size.height, 1);
      const targetPx = Math.max(140, Math.round(cardWidth * dpr));
      const scale = Math.min(2, Math.max(0.15, targetPx / maxPt));
      const key = pageRenderKey(docId, sourcePage, scale);

      const cached = cacheRef.current!.get(key);
      if (cached) {
        setUrls((prev) => {
          if (prev.get(sourcePage) === cached) return prev;
          const next = new Map(prev);
          next.set(sourcePage, cached);
          return next;
        });
        return;
      }

      queueRef.current!.enqueue({
        key,
        run: async () => {
          const bytes = await pdfViewRender(docId, sourcePage, scale);
          const blob = new Blob([bytes], { type: "image/png" });
          return URL.createObjectURL(blob);
        },
        onResult: (url) => {
          cacheRef.current!.set(key, url);
          setUrls((prev) => {
            const next = new Map(prev);
            next.set(sourcePage, url);
            return next;
          });
        },
        onDiscard: (url) => URL.revokeObjectURL(url),
      });
    },
    [cardWidth, docId],
  );

  useEffect(() => {
    if (!activeInfo || virtualRows.length === 0) return;
    const visibleSources = new Set<number>();
    for (let i = 0; i < virtualRows.length; i += 1) {
      const startIdx = virtualRows[i].index * columns;
      const endIdx = Math.min(items.length, startIdx + columns);
      for (let idx = startIdx; idx < endIdx; idx += 1) {
        visibleSources.add(items[idx].source);
      }
    }

    queueRef.current!.prune((key) => {
      const sourceNum = Number(key.split(":")[1]);
      return visibleSources.has(sourceNum);
    });

    for (const sourcePage of visibleSources) {
      const size = activeInfo.pages[sourcePage - 1];
      if (size) requestSourcePage(sourcePage, size);
    }
  }, [activeInfo, columns, items, requestSourcePage, virtualRows]);

  // Selection & editing commands.
  const applyEdit = useCallback((nextItems: OrganizeItem[], note: string) => {
    setHistory((prev) => pushHistory(prev, nextItems));
    announce(note);
  }, [announce]);

  const handleRotate = useCallback(
    (delta: 90 | -90) => {
      if (running || selected.size === 0) return;
      playSound("click");
      const next = rotateSelected(itemsRef.current, selected, delta);
      const label = delta > 0 ? "90° à direita" : "90° à esquerda";
      applyEdit(
        next,
        selected.size === 1
          ? `1 página girada em ${label}.`
          : `${formatCount(selected.size)} páginas giradas em ${label}.`,
      );
    },
    [applyEdit, playSound, running, selected],
  );

  const handleDuplicate = useCallback(() => {
    if (running || selected.size === 0) return;
    playSound("click");
    const dup = duplicateSelected(itemsRef.current, selected, () => {
      dupCounterRef.current += 1;
      return `dup-${dupCounterRef.current}`;
    });
    if (dup.createdUids.length === 0) return;
    applyEdit(
      dup.items,
      dup.createdUids.length === 1
        ? "1 página duplicada."
        : `${formatCount(dup.createdUids.length)} páginas duplicadas.`,
    );
    setSelected(new Set(dup.createdUids));
  }, [applyEdit, playSound, running, selected]);

  const handleDelete = useCallback(() => {
    if (running || selected.size === 0) return;
    const remaining = deleteSelected(itemsRef.current, selected);
    if (!remaining) {
      say({
        tone: "info",
        text: "O PDF precisa ficar com pelo menos uma página.",
      });
      announce("Não é possível excluir todas as páginas.");
      return;
    }
    playSound("click");
    const removedCount = itemsRef.current.length - remaining.length;
    setSelected(new Set());
    setKeyboardGrabbed(false);
    setFocusedIndex((prev) => Math.min(prev, remaining.length - 1));
    applyEdit(
      remaining,
      removedCount === 1
        ? "1 página removida."
        : `${formatCount(removedCount)} páginas removidas.`,
    );
  }, [announce, applyEdit, playSound, running, say, selected]);

  const handleUndo = useCallback(() => {
    if (running || history.past.length === 0) return;
    playSound("click");
    setHistory((prev) => undoHistory(prev));
    setSelected(new Set());
    setKeyboardGrabbed(false);
    announce("Alteração desfeita.");
  }, [announce, history.past.length, playSound, running]);

  const handleRedo = useCallback(() => {
    if (running || history.future.length === 0) return;
    playSound("click");
    setHistory((prev) => redoHistory(prev));
    setSelected(new Set());
    setKeyboardGrabbed(false);
    announce("Alteração refeita.");
  }, [announce, history.future.length, playSound, running]);

  const handleRestore = useCallback(() => {
    if (!activeInfo || running || !dirty) return;
    playSound("click");
    const fresh = createInitialItems(activeInfo.pages.length);
    applyEdit(fresh, "Ordem e páginas originais restauradas.");
    setSelected(new Set());
    setKeyboardGrabbed(false);
    setFocusedIndex(0);
  }, [activeInfo, applyEdit, dirty, playSound, running]);

  // Global keyboard shortcuts (Ctrl+Z, Ctrl+Shift+Z / Ctrl+Y) while organizing.
  useEffect(() => {
    if (!activeInfo || result) return;
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (target?.tagName === "INPUT" || target?.tagName === "TEXTAREA") return;
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) handleRedo();
        else handleUndo();
      } else if (mod && e.key.toLowerCase() === "y") {
        e.preventDefault();
        handleRedo();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeInfo, handleRedo, handleUndo, result]);

  // Pointer-based drag-and-drop (never HTML5 drag, so Tauri's file drop never intercepts it).
  const computeDropSlotFromPoint = useCallback(
    (clientX: number, clientY: number): number | null => {
      const container = scrollRef.current;
      if (!container) return null;
      const cards = container.querySelectorAll<HTMLElement>("[data-org-index]");
      let bestIndex = -1;
      let bestDist = Infinity;
      let insertAfter = false;

      cards.forEach((card) => {
        const rect = card.getBoundingClientRect();
        const cx = rect.left + rect.width / 2;
        const cy = rect.top + rect.height / 2;
        const dx = clientX - cx;
        const dy = clientY - cy;
        const dist = dx * dx + dy * dy;
        if (dist < bestDist) {
          bestDist = dist;
          bestIndex = Number(card.dataset.orgIndex);
          insertAfter = clientX > cx;
        }
      });

      if (bestIndex < 0) return null;
      return insertAfter ? bestIndex + 1 : bestIndex;
    },
    [],
  );

  useEffect(() => {
    if (!drag) return;

    const onPointerMove = (e: PointerEvent) => {
      const current = dragRef.current;
      if (!current) return;
      const dx = e.clientX - current.startX;
      const dy = e.clientY - current.startY;
      const active = current.active || Math.hypot(dx, dy) >= DRAG_THRESHOLD_PX;
      if (!active) return;

      // Auto-scroll virtualized grid when dragging near edges.
      const scroller = scrollRef.current;
      if (scroller) {
        const box = scroller.getBoundingClientRect();
        if (e.clientY < box.top + 48) scroller.scrollTop -= 14;
        else if (e.clientY > box.bottom - 48) scroller.scrollTop += 14;
      }

      const dropSlot = computeDropSlotFromPoint(e.clientX, e.clientY);
      setDrag({
        ...current,
        active: true,
        clientX: e.clientX,
        clientY: e.clientY,
        dropSlot,
      });
    };

    const onPointerUp = () => {
      const current = dragRef.current;
      setDrag(null);
      if (!current || !current.active || current.dropSlot === null) return;
      const next = reorderSelected(itemsRef.current, current.dragUids, current.dropSlot);
      if (next !== itemsRef.current) {
        playSound("drop");
        setHistory((prev) => pushHistory(prev, next));
        setSelected(new Set(current.dragUids));
        announce(
          current.dragUids.size === 1
            ? `1 página movida para a posição ${Math.min(next.length, current.dropSlot + 1)}.`
            : `${formatCount(current.dragUids.size)} páginas movidas.`,
        );
      }
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerUp);
    };
  }, [announce, computeDropSlotFromPoint, drag !== null, playSound]);

  const handleCardPointerDown = (
    e: ReactPointerEvent<HTMLDivElement>,
    item: OrganizeItem,
    index: number,
  ) => {
    if (running || e.button !== 0) return;
    if ((e.target as HTMLElement).closest("button")) return;
    const dragUids = selected.has(item.uid) ? new Set(selected) : new Set([item.uid]);
    setDrag({
      anchorUid: item.uid,
      dragUids,
      startX: e.clientX,
      startY: e.clientY,
      clientX: e.clientX,
      clientY: e.clientY,
      active: false,
      dropSlot: index,
    });
  };

  const handleCardClick = (
    item: OrganizeItem,
    index: number,
    modifiers: { ctrl: boolean; meta: boolean; shift: boolean },
  ) => {
    if (running) return;
    setFocusedIndex(index);
    setKeyboardGrabbed(false);

    if (modifiers.shift && anchorIndexRef.current !== null) {
      const lo = Math.min(anchorIndexRef.current, index);
      const hi = Math.max(anchorIndexRef.current, index);
      const rangeUids = new Set<string>();
      for (let i = lo; i <= hi; i += 1) {
        if (items[i]) rangeUids.add(items[i].uid);
      }
      setSelected(rangeUids);
      return;
    }

    anchorIndexRef.current = index;
    if (modifiers.ctrl || modifiers.meta) {
      setSelected((prev) => {
        const next = new Set(prev);
        if (next.has(item.uid)) next.delete(item.uid);
        else next.add(item.uid);
        return next;
      });
      return;
    }

    setSelected((prev) => (prev.size === 1 && prev.has(item.uid) ? new Set() : new Set([item.uid])));
  };

  const focusCardAt = useCallback(
    (index: number) => {
      const clamped = Math.max(0, Math.min(itemsRef.current.length - 1, index));
      setFocusedIndex(clamped);
      const row = Math.floor(clamped / columns);
      virtualizer.scrollToIndex(row, { align: "auto" });
      requestAnimationFrame(() => {
        scrollRef.current
          ?.querySelector<HTMLElement>(`[data-org-index="${clamped}"]`)
          ?.focus({ preventScroll: true });
      });
    },
    [columns, virtualizer],
  );

  const handleCardKeyDown = (
    e: KeyboardEvent<HTMLDivElement>,
    item: OrganizeItem,
    index: number,
  ) => {
    if (running) return;
    const mod = e.ctrlKey || e.metaKey;

    if (mod && e.key.toLowerCase() === "a") {
      e.preventDefault();
      setSelected(new Set(items.map((it) => it.uid)));
      announce(`Todas as ${formatCount(items.length)} páginas selecionadas.`);
      return;
    }

    if (e.key === "Escape") {
      if (keyboardGrabbed) {
        e.preventDefault();
        setKeyboardGrabbed(false);
        announce("Reordenação encerrada.");
      } else if (selected.size > 0) {
        e.preventDefault();
        setSelected(new Set());
        announce("Seleção limpa.");
      }
      return;
    }

    if (e.key === " " || e.key === "Enter") {
      e.preventDefault();
      if (keyboardGrabbed) {
        setKeyboardGrabbed(false);
        announce(`Página solta na posição ${index + 1}.`);
      } else {
        handleCardClick(item, index, { ctrl: true, meta: false, shift: e.shiftKey });
      }
      return;
    }

    if (e.key.toLowerCase() === "g" && !mod) {
      e.preventDefault();
      const activeSet = selected.has(item.uid) ? selected : new Set([item.uid]);
      setSelected(activeSet);
      setKeyboardGrabbed((prev) => {
        const next = !prev;
        announce(
          next
            ? `${activeSet.size === 1 ? "Página agarrada" : `${formatCount(activeSet.size)} páginas agarradas`}. Use as setas para mover e Espaço ou Enter para soltar.`
            : `Solto na posição ${index + 1}.`,
        );
        return next;
      });
      return;
    }

    const arrowDelta =
      e.key === "ArrowLeft"
        ? -1
        : e.key === "ArrowRight"
          ? 1
          : e.key === "ArrowUp"
            ? -columns
            : e.key === "ArrowDown"
              ? columns
              : 0;

    if (arrowDelta !== 0) {
      e.preventDefault();
      if (keyboardGrabbed || e.altKey) {
        const moveSet = selected.has(item.uid) ? selected : new Set([item.uid]);
        if (!selected.has(item.uid)) setSelected(moveSet);
        const next = moveSelectedBy(itemsRef.current, moveSet, arrowDelta);
        if (next !== itemsRef.current) {
          setHistory((prev) => pushHistory(prev, next));
          const newIdx = next.findIndex((it) => it.uid === item.uid);
          if (newIdx !== -1) focusCardAt(newIdx);
          announce(
            moveSet.size === 1
              ? `Página movida para a posição ${newIdx + 1} de ${next.length}.`
              : `${formatCount(moveSet.size)} páginas movidas.`,
          );
        }
      } else {
        const target = Math.max(0, Math.min(items.length - 1, index + arrowDelta));
        if (e.shiftKey) {
          const anchor = anchorIndexRef.current ?? index;
          anchorIndexRef.current = anchor;
          const lo = Math.min(anchor, target);
          const hi = Math.max(anchor, target);
          const nextSel = new Set<string>();
          for (let i = lo; i <= hi; i += 1) {
            if (items[i]) nextSel.add(items[i].uid);
          }
          setSelected(nextSel);
        }
        focusCardAt(target);
      }
      return;
    }

    if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      if (!selected.has(item.uid)) {
        const remaining = deleteSelected(itemsRef.current, new Set([item.uid]));
        if (!remaining) {
          say({ tone: "info", text: "O PDF precisa ficar com pelo menos uma página." });
          return;
        }
        applyEdit(remaining, "1 página removida.");
        focusCardAt(Math.min(index, remaining.length - 1));
      } else {
        handleDelete();
      }
      return;
    }

    if (e.key.toLowerCase() === "r" && !mod) {
      e.preventDefault();
      if (!selected.has(item.uid)) {
        const next = rotateSelected(itemsRef.current, new Set([item.uid]), e.shiftKey ? -90 : 90);
        applyEdit(next, e.shiftKey ? "Página girada 90° à esquerda." : "Página girada 90° à direita.");
      } else {
        handleRotate(e.shiftKey ? -90 : 90);
      }
      return;
    }

    if (e.key.toLowerCase() === "d" && !mod) {
      e.preventDefault();
      if (!selected.has(item.uid)) {
        const dup = duplicateSelected(itemsRef.current, new Set([item.uid]), () => {
          dupCounterRef.current += 1;
          return `dup-${dupCounterRef.current}`;
        });
        applyEdit(dup.items, "1 página duplicada.");
        setSelected(new Set(dup.createdUids));
      } else {
        handleDuplicate();
      }
    }
  };

  const handleSave = async () => {
    if (!activeInfo || runningRef.current || items.length === 0) return;

    startedFromButtonRef.current = true;
    const suggested = suggestToolOutputPath(activeInfo.path, "organizado");
    let output: string | null;
    try {
      output = await resolveSavePdfPath(suggested, (defaultPath) =>
        pickSavePdfPath(defaultPath, "Salvar PDF organizado"),
      );
    } catch (err) {
      startedFromButtonRef.current = false;
      say({
        tone: "error",
        text: "Não consegui abrir a janela para escolher onde salvar.",
        detail: err instanceof Error ? err.message : String(err),
      });
      return;
    }

    if (!output) {
      startedFromButtonRef.current = false;
      return;
    }

    runningRef.current = true;
    setRunning(true);
    setCancelling(false);
    setProgress(null);

    try {
      const report = await organizePdf({
        input: activeInfo.path,
        password: passwordRef.current,
        edits: toPageEdits(items),
        output,
        replace: true,
      });
      setShouldFocusResult(startedFromButtonRef.current);
      setResult(report);
      closeActiveDoc();
      wipeSecret();
      playSound("success");
      if (report.signedInput) {
        say({ tone: "warning", text: signedInputWarning(activeInfo.path) });
      }
    } catch (err) {
      const parsed = parsePdfToolError(err);
      const msg = formatPdfToolError(parsed);
      say({ tone: msg.tone, text: msg.text, detail: msg.detail });
    } finally {
      runningRef.current = false;
      startedFromButtonRef.current = false;
      setRunning(false);
      setCancelling(false);
      setProgress(null);
    }
  };

  const handleCancel = async () => {
    if (!runningRef.current || cancelling) return;
    setCancelling(true);
    try {
      await cancelPdfTool();
    } catch (err) {
      setCancelling(false);
      say({
        tone: "error",
        text: "Não consegui cancelar a operação.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const renderSuccess = () => {
    if (!result) return null;
    const { fileName, folder } = splitPath(result.output);
    const facts: SuccessCardFact[] = [
      { value: mergeCopy.pageCount(result.pages) },
      { value: formatBytes(result.bytes) },
    ];
    if (folder) facts.push({ label: "Pasta", value: folder, title: result.output });
    if (result.signedInput) facts.push({ value: "Assinatura digital não preservada" });

    const secondaryActions: SuccessCardAction[] = [
      {
        label: "Mostrar na pasta",
        icon: FolderOpen,
        onClick: () => {
          playSound("click");
          void revealFile(result.output).catch((err) =>
            say({
              tone: "error",
              text: "Não consegui abrir a pasta do arquivo.",
              detail: err instanceof Error ? err.message : String(err),
            }),
          );
        },
      },
      {
        label: "Números de página",
        icon: Hash,
        onClick: () => {
          playSound("click");
          openTool("number-pages-pdf", [result.output]);
        },
      },
      {
        label: "Organizar outro",
        icon: LayoutGrid,
        onClick: () => {
          playSound("click");
          resetToolNow();
        },
      },
    ];

    return (
      <SuccessCard
        tone="success"
        title="Pronto! PDF organizado e salvo"
        description={fileName || result.output}
        facts={facts}
        primaryAction={{
          label: "Ver PDF",
          icon: FileText,
          onClick: () => {
            playSound("click");
            openDocument({ kind: "pdf", path: result.output });
          },
        }}
        secondaryActions={secondaryActions}
        autoFocus={shouldFocusResult}
      />
    );
  };

  const progressPercent =
    progress && progress.total > 0 ? Math.round((progress.done / progress.total) * 100) : 0;

  return (
    <PdfToolShell
      icon={LayoutGrid}
      title="Organizar PDF"
      description="Arraste para mudar a ordem, duplique, gire ou exclua páginas. Tudo funciona no mouse e no teclado."
      layout={result || loadState.status !== "ready" ? "stack" : "grid"}
      fileBar={
        !result && loadState.status === "ready" ? (
          <PdfFileBar
            path={loadState.info.path}
            pages={items.length}
            bytes={loadState.info.bytes}
            locked={loadState.locked}
            busy={running}
            onChangeFile={(next) => requestGuardedAction(() => void openFileNow(next))}
            onClear={() => requestGuardedAction(resetToolNow)}
            extra={
              dirty ? (
                <Badge variant="secondary" className="text-[11px]">
                  Alterado
                </Badge>
              ) : null
            }
          />
        ) : !result && (loadState.status === "locked" || loadState.status === "error") ? (
          <PdfFileBar
            path={loadState.path}
            busy={running}
            onChangeFile={(next) => void openFileNow(next)}
            onClear={resetToolNow}
          />
        ) : null
      }
    >
      {/* Screen-reader live region */}
      <div role="status" aria-live="polite" aria-atomic="true" className="sr-only">
        {announcement}
      </div>

      {result ? (
        renderSuccess()
      ) : loadState.status === "empty" ? (
        <PdfDropZone
          isDragging={isDraggingFile}
          onPickFile={(path) => void openFileNow(path)}
          title="Arraste o PDF que você quer organizar"
          subtitle="Reordene, duplique, gire ou apague páginas com desfazer e refazer. O arquivo original nunca muda."
          focusTrigger={focusDropSeq}
        />
      ) : loadState.status === "loading" ? (
        <div className="rounded-2xl border bg-card p-8 text-center text-sm text-muted-foreground">
          Lendo o PDF…
        </div>
      ) : loadState.status === "locked" ? (
        <div className="flex justify-center py-2">
          <PasswordPrompt
            mode="locked"
            fileName={splitPath(loadState.path).fileName || loadState.path}
            error={loadState.error}
            busy={loadState.submitting}
            description="Esse PDF pede senha. O arquivo organizado continua protegido com essa mesma senha."
            submitLabel="Desbloquear para organizar"
            onSubmit={(pwd) => openFileNow(loadState.path, pwd, true)}
            onCancel={resetToolNow}
          />
        </div>
      ) : loadState.status === "error" ? (
        <div className="flex flex-col items-center gap-3 rounded-2xl border border-destructive/30 bg-destructive/[0.05] p-6 text-center">
          <CircleAlert className="size-6 text-destructive" aria-hidden="true" />
          <p className="text-sm font-medium">{formatPdfToolError(loadState.error).text}</p>
          <Button type="button" variant="outline" size="sm" onClick={resetToolNow}>
            Escolher outro PDF
          </Button>
        </div>
      ) : (
        <>
          {loadState.signed ? <SignedWarning /> : null}

          {/* Toolbar */}
          <section className="flex flex-wrap items-center justify-between gap-2.5 rounded-2xl border bg-card p-3.5 shadow-xs">
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge variant="secondary" className="tabular-nums">
                {selected.size > 0
                  ? `${formatCount(selected.size)} selecionada${selected.size === 1 ? "" : "s"}`
                  : mergeCopy.pageCount(items.length)}
              </Badge>
              <Button
                type="button"
                variant="ghost"
                size="xs"
                disabled={running}
                onClick={() => {
                  setSelected(new Set(items.map((it) => it.uid)));
                  announce(`Todas as ${formatCount(items.length)} páginas selecionadas.`);
                }}
              >
                Selecionar todas
              </Button>
              {selected.size > 0 ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="xs"
                  disabled={running}
                  onClick={() => {
                    setSelected(new Set());
                    setKeyboardGrabbed(false);
                  }}
                >
                  Limpar seleção
                </Button>
              ) : null}
            </div>

            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={running || selected.size === 0}
                title="Girar 90° à esquerda (Shift+R)"
                data-testid="organize-rotate-left"
                onClick={() => handleRotate(-90)}
              >
                <RotateCcw className="size-3.5" aria-hidden="true" />
                <span className="hidden sm:inline">Esquerda</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={running || selected.size === 0}
                title="Girar 90° à direita (R)"
                data-testid="organize-rotate-right"
                onClick={() => handleRotate(90)}
              >
                <RotateCwLucide className="size-3.5" aria-hidden="true" />
                <span className="hidden sm:inline">Direita</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={running || selected.size === 0}
                title="Duplicar selecionadas (D)"
                data-testid="organize-duplicate"
                onClick={handleDuplicate}
              >
                <CopyPlus className="size-3.5" aria-hidden="true" />
                <span className="hidden sm:inline">Duplicar</span>
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={running || selected.size === 0}
                title="Excluir selecionadas (Delete)"
                data-testid="organize-delete"
                className="hover:border-destructive/40 hover:bg-destructive/10 hover:text-destructive"
                onClick={handleDelete}
              >
                <Trash2 className="size-3.5" aria-hidden="true" />
                <span className="hidden sm:inline">Excluir</span>
              </Button>

              <span aria-hidden="true" className="mx-1 h-5 w-px bg-border" />

              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={running || history.past.length === 0}
                aria-label="Desfazer"
                title="Desfazer (Ctrl+Z)"
                data-testid="organize-undo"
                onClick={handleUndo}
              >
                <Undo2 className="size-4" />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                disabled={running || history.future.length === 0}
                aria-label="Refazer"
                title="Refazer (Ctrl+Shift+Z)"
                data-testid="organize-redo"
                onClick={handleRedo}
              >
                <Redo2 className="size-4" />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={running || !dirty}
                data-testid="organize-restore"
                onClick={handleRestore}
              >
                Restaurar
              </Button>
            </div>
          </section>

          <p className="text-xs text-muted-foreground">
            Arraste uma ou várias páginas selecionadas. No teclado: setas navegam,{" "}
            <kbd className="rounded border px-1 font-mono text-[11px]">Espaço</kbd> seleciona,{" "}
            <kbd className="rounded border px-1 font-mono text-[11px]">Alt+Setas</kbd> ou{" "}
            <kbd className="rounded border px-1 font-mono text-[11px]">G</kbd> move,{" "}
            <kbd className="rounded border px-1 font-mono text-[11px]">R</kbd> gira,{" "}
            <kbd className="rounded border px-1 font-mono text-[11px]">D</kbd> duplica,{" "}
            <kbd className="rounded border px-1 font-mono text-[11px]">Del</kbd> exclui.
          </p>

          {/* Virtualized draggable grid */}
          <div
            ref={scrollRef}
            role="grid"
            aria-label="Grade de páginas para organizar"
            data-testid="organize-grid"
            className="max-h-[560px] overflow-y-auto rounded-xl border bg-muted/35 p-3 select-none"
          >
            <div className="relative w-full" style={{ height: `${virtualizer.getTotalSize()}px` }}>
              {virtualRows.map((virtualRow) => {
                const startIdx = virtualRow.index * columns;
                const rowItems = items.slice(startIdx, startIdx + columns);
                return (
                  <div
                    key={virtualRow.key}
                    role="row"
                    className="absolute top-0 left-0 grid w-full"
                    style={{
                      transform: `translateY(${virtualRow.start}px)`,
                      gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                      gap: `${ROW_GAP_PX}px`,
                    }}
                  >
                    {rowItems.map((item, offset) => {
                      const index = startIdx + offset;
                      const isSel = selected.has(item.uid);
                      const isDragSource = Boolean(drag?.active && drag.dragUids.has(item.uid));
                      const showBefore = Boolean(drag?.active && drag.dropSlot === index);
                      const showAfter = Boolean(
                        drag?.active && index === items.length - 1 && drag.dropSlot === items.length,
                      );
                      const url = urls.get(item.source);
                      const size = loadState.info.pages[item.source - 1] ?? { width: 595, height: 842 };

                      return (
                        <div
                          key={item.uid}
                          role="gridcell"
                          tabIndex={index === focusedIndex ? 0 : -1}
                          aria-selected={isSel}
                          aria-label={`Posição ${index + 1}, página original ${item.source}${item.turn ? `, girada ${item.turn} graus` : ""}${isSel ? ", selecionada" : ""}`}
                          data-org-index={index}
                          data-org-uid={item.uid}
                          data-testid={`organize-card-${index + 1}`}
                          onPointerDown={(e) => handleCardPointerDown(e, item, index)}
                          onClick={(e) =>
                            handleCardClick(item, index, {
                              ctrl: e.ctrlKey,
                              meta: e.metaKey,
                              shift: e.shiftKey,
                            })
                          }
                          onKeyDown={(e) => handleCardKeyDown(e, item, index)}
                          className={cn(
                            "group relative flex cursor-grab flex-col items-center rounded-xl border p-2 text-center transition-colors outline-none active:cursor-grabbing",
                            "focus-visible:ring-3 focus-visible:ring-ring/50",
                            isSel
                              ? "border-primary bg-primary/[0.08] ring-2 ring-primary/30"
                              : "border-border/70 bg-card hover:border-foreground/20",
                            isDragSource && "border-dashed opacity-40",
                            keyboardGrabbed && isSel && "ring-primary",
                          )}
                        >
                          {showBefore ? (
                            <span
                              aria-hidden="true"
                              className="pointer-events-none absolute top-2 bottom-2 -left-2 z-10 w-1 rounded-full bg-primary"
                            />
                          ) : null}
                          {showAfter ? (
                            <span
                              aria-hidden="true"
                              className="pointer-events-none absolute top-2 -right-2 bottom-2 z-10 w-1 rounded-full bg-primary"
                            />
                          ) : null}

                          <div
                            className="relative grid w-full place-items-center overflow-hidden rounded-lg bg-background/90 ring-1 ring-border/70"
                            style={{ height: `${thumbFrameHeight}px` }}
                          >
                            {url ? (
                              <img
                                src={url}
                                alt={`Página original ${item.source}`}
                                draggable={false}
                                style={
                                  item.turn
                                    ? {
                                        transform: `rotate(${item.turn}deg)${item.turn % 180 !== 0 ? " scale(0.76)" : ""}`,
                                      }
                                    : undefined
                                }
                                className="max-h-full max-w-full object-contain shadow-xs transition-transform duration-200 motion-reduce:transition-none"
                              />
                            ) : (
                              <div
                                className="h-3/4 w-3/4 animate-pulse rounded bg-muted motion-reduce:animate-none"
                                style={{
                                  aspectRatio: `${Math.max(size.width, 1)} / ${Math.max(size.height, 1)}`,
                                }}
                              />
                            )}

                            <span
                              aria-hidden="true"
                              className="absolute top-1.5 left-1.5 grid size-5 place-items-center rounded bg-background/85 text-muted-foreground opacity-75 ring-1 ring-border/60 group-hover:opacity-100"
                            >
                              <GripVertical className="size-3.5" />
                            </span>

                            {item.turn !== 0 ? (
                              <span className="absolute top-1.5 right-1.5 rounded-md bg-primary px-1.5 py-0.5 text-[10px] font-semibold text-primary-foreground shadow-xs tabular-nums">
                                {item.turn === 270 ? "-90°" : `+${item.turn}°`}
                              </span>
                            ) : null}
                          </div>

                          <div className="mt-1.5 flex w-full items-center justify-between gap-1 px-0.5 text-xs tabular-nums">
                            <span className="font-semibold text-foreground">{index + 1}</span>
                            {item.source !== index + 1 ? (
                              <span className="truncate text-[11px] text-muted-foreground">
                                orig. {item.source}
                              </span>
                            ) : (
                              <span className="text-[11px] text-muted-foreground">
                                Pág. {item.source}
                              </span>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                );
              })}
            </div>
          </div>

          {/* Portaled pointer drag ghost */}
          {drag?.active
            ? createPortal(
                <div
                  aria-hidden="true"
                  style={{
                    position: "fixed",
                    left: `${drag.clientX + 14}px`,
                    top: `${drag.clientY + 14}px`,
                    zIndex: 60,
                  }}
                  className="pointer-events-none flex items-center gap-2 rounded-xl border border-primary/50 bg-card/95 px-3 py-2 text-xs font-semibold text-foreground shadow-lg"
                >
                  <GripVertical className="size-3.5 text-primary" />
                  <span>
                    {drag.dragUids.size === 1
                      ? "Movendo 1 página"
                      : `Movendo ${formatCount(drag.dragUids.size)} páginas`}
                  </span>
                </div>,
                document.body,
              )
            : null}

          {/* Save / progress footer */}
          <section className="flex flex-col gap-3 rounded-2xl border bg-card p-5 shadow-xs">
            {running ? (
              <div className="flex flex-col gap-2.5">
                <div className="flex items-center justify-between text-xs text-muted-foreground tabular-nums">
                  <span>
                    {progress?.phase === "saving"
                      ? "Salvando o PDF organizado…"
                      : progress
                        ? `Montando páginas… ${formatCount(progress.done)} de ${formatCount(progress.total)}`
                        : "Preparando…"}
                  </span>
                  <span>{progressPercent}%</span>
                </div>
                <Progress value={progressPercent} />
                <div className="flex justify-end">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={cancelling}
                    onClick={() => void handleCancel()}
                  >
                    {cancelling ? "Cancelando…" : "Cancelar"}
                  </Button>
                </div>
              </div>
            ) : (
              <div className="flex flex-wrap items-center justify-between gap-3">
                <span className="text-xs text-muted-foreground tabular-nums">
                  {mergeCopy.pageCount(items.length)} no novo PDF. Vou pedir onde salvar.
                </span>
                <AnimateIcon animateOnHover asChild>
                  <Button
                    type="button"
                    size="lg"
                    disabled={items.length === 0 || !dirty}
                    data-testid="organize-submit-button"
                    onBlur={() => {
                      startedFromButtonRef.current = false;
                    }}
                    onClick={() => void handleSave()}
                  >
                    <LayoutGrid />
                    Salvar PDF organizado
                  </Button>
                </AnimateIcon>
              </div>
            )}
          </section>
        </>
      )}

      {/* Local discard confirmation for Trocar PDF / Limpar */}
      <Dialog
        open={confirmDiscard !== null}
        onOpenChange={(open) => {
          if (!open) setConfirmDiscard(null);
        }}
      >
        <DialogContent showCloseButton={false}>
          <DialogHeader>
            <DialogTitle>Descartar alterações não salvas?</DialogTitle>
            <DialogDescription>
              Você mudou as páginas desse PDF. Se trocar ou limpar agora, essas alterações serão
              perdidas.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setConfirmDiscard(null)}>
              Continuar organizando
            </Button>
            <Button
              type="button"
              variant="destructive"
              onClick={() => {
                const fn = confirmDiscard?.action;
                setConfirmDiscard(null);
                fn?.();
              }}
            >
              Descartar alterações
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </PdfToolShell>
  );
}
