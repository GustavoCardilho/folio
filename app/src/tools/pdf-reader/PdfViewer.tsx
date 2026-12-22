import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from "react";
import { AnimateIcon } from "@animate-ui/react/icons";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  ExternalLink as ExternalLinkIcon,
  FileText,
  ListTree,
  Maximize2,
  MessageCircle,
  Minus,
  Plus,
  RefreshCw,
  Search as SearchIcon,
} from "lucide-react";

import {
  openExternal,
  openPdf,
  pdfViewCheckChanged,
  pdfViewClose,
  pdfViewOpen,
  pdfViewRender,
  pdfViewSearch,
  pdfViewText,
  revealFile,
} from "@/api";
import { ArrowLeft } from "@/components/animate-ui/icons/arrow-left";
import { FolderOpen } from "@/components/animate-ui/icons/folder-open";
import { X } from "@/components/animate-ui/icons/x";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { useFolio } from "@/folio/folio";
import { cn } from "@/lib/utils";
import { formatCount } from "@/tools/merge-pdf/copy";
import { splitPath } from "@/tools/merge-pdf/list";
import { formatPdfToolError, parsePdfToolError } from "@/tools/pdf-tool/errors";
import { BoundedLruCache, pageRenderKey, RenderQueue } from "@/tools/pdf-tool/page-cache";
import { PasswordPrompt } from "@/tools/pdf-tool/PasswordPrompt";
import type {
  OutlineItem,
  PageSearchHits,
  PageSize,
  PdfToolError,
  PdfViewInfo,
  Rect,
  TextLine,
} from "@/tools/pdf-tool/types";
import {
  computePageScale,
  flattenSearchHits,
  parsePageInput,
  splitTextSegments,
  stepZoom,
  wrapSearchIndex,
  type FlatSearchHit,
  type ZoomMode,
} from "./logic";
import { usePdfReader } from "./reader";

const PAGE_IMAGE_CACHE_LIMIT = 24;
const PAGE_TEXT_CACHE_LIMIT = 30;
const RENDER_CONCURRENCY = 2;
const PAGE_GAP_PX = 16;
const DISK_CHECK_INTERVAL_MS = 5000;

export interface PdfViewerProps {
  path: string;
  /** 1-based page to jump to once opened. */
  initialPage?: number;
  /** Full page (clears SidebarTrigger) or inside the resizable side panel. */
  variant?: "page" | "panel";
  /** Full-page mode: return to the PDF recents/open screen. */
  onBack?: () => void;
  /** Full-page mode: pick another PDF file from disk. */
  onOpenOther?: () => void;
  /** Panel mode: attach this PDF and open the Folio chat. */
  onAskFolio?: () => void;
  /** The page in view, each time it changes. */
  onPageChange?: (path: string, page: number) => void;
  /** Panel mode: promote the PDF to the full-page PDF reader at the current page. */
  onExpandFullScreen?: (currentPage: number) => void;
  /** Panel mode: close the side panel. */
  onClose?: () => void;
}

type OpenState =
  | { status: "loading" }
  | { status: "locked"; error: string | null; submitting: boolean }
  | { status: "error"; error: PdfToolError }
  | { status: "ready"; info: PdfViewInfo };

interface TextLayerProps {
  lines: readonly TextLine[];
  scale: number;
  onOpenLink: (url: string) => void;
}

/**
 * Transparent selectable text layer positioned in reading order over the page
 * image. Renders strictly plain React text (never HTML from the PDF) and opens
 * detected http/https/mailto URLs only via the backend URL validator.
 */
const PageTextLayer = memo(function PageTextLayer({ lines, scale, onOpenLink }: TextLayerProps) {
  return (
    <div
      data-testid="pdf-text-layer"
      className="absolute inset-0 overflow-hidden select-text"
      style={{ lineHeight: 1 }}
    >
      {lines.map((line, index) => {
        const left = line.bbox.x0 * scale;
        const top = line.bbox.y0 * scale;
        const width = Math.max(1, (line.bbox.x1 - line.bbox.x0) * scale);
        const height = Math.max(6, (line.bbox.y1 - line.bbox.y0) * scale);
        const fontSize = Math.max(6, height * 0.88);
        const segments = splitTextSegments(line.text);

        return (
          <div
            key={index}
            className="absolute origin-top-left whitespace-pre text-transparent selection:bg-primary/25"
            style={{
              left: `${left}px`,
              top: `${top}px`,
              minWidth: `${width}px`,
              height: `${height}px`,
              fontSize: `${fontSize}px`,
            }}
          >
            {segments.map((seg, segIndex) =>
              seg.kind === "link" ? (
                <a
                  key={segIndex}
                  href={seg.url}
                  rel="noreferrer"
                  onClick={(e) => {
                    e.preventDefault();
                    const selection = window.getSelection();
                    if (selection && !selection.isCollapsed && selection.toString().length > 0) {
                      return;
                    }
                    onOpenLink(seg.url);
                  }}
                  title={seg.url}
                  className="cursor-pointer rounded-xs hover:bg-primary/15 hover:underline hover:decoration-primary/70"
                >
                  {seg.value}
                </a>
              ) : (
                <span key={segIndex}>{seg.value}</span>
              ),
            )}
          </div>
        );
      })}
    </div>
  );
});

interface PageHighlightsProps {
  hits: readonly { boxes: Rect[]; isActive: boolean }[];
  scale: number;
}

const PageHighlights = memo(function PageHighlights({ hits, scale }: PageHighlightsProps) {
  if (hits.length === 0) return null;
  return (
    <div
      aria-hidden="true"
      data-testid="pdf-search-highlights"
      className="pointer-events-none absolute inset-0"
    >
      {hits.map((hit, hitIdx) =>
        hit.boxes.map((box, boxIdx) => (
          <span
            key={`${hitIdx}-${boxIdx}`}
            data-active={hit.isActive ? "true" : undefined}
            className={cn(
              "absolute rounded-xs",
              hit.isActive
                ? "bg-primary/35 ring-2 ring-primary/80"
                : "bg-warning/40 ring-1 ring-warning/60",
            )}
            style={{
              left: `${box.x0 * scale}px`,
              top: `${box.y0 * scale}px`,
              width: `${Math.max(2, (box.x1 - box.x0) * scale)}px`,
              height: `${Math.max(4, (box.y1 - box.y0) * scale)}px`,
            }}
          />
        )),
      )}
    </div>
  );
});

function OutlineTree({
  items,
  depth = 0,
  onSelect,
}: {
  items: readonly OutlineItem[];
  depth?: number;
  onSelect: (page: number) => void;
}) {
  return (
    <ul className={cn("flex flex-col gap-0.5", depth > 0 && "ml-3 border-l border-border/60 pl-2")}>
      {items.map((item, idx) => (
        <li key={`${depth}-${idx}-${item.title}`}>
          <button
            type="button"
            disabled={item.page === null}
            onClick={() => item.page !== null && onSelect(item.page)}
            className={cn(
              "flex w-full items-center justify-between gap-2 rounded-md px-2 py-1 text-left text-xs transition-colors",
              item.page !== null
                ? "text-foreground/90 hover:bg-accent"
                : "cursor-default text-muted-foreground",
            )}
          >
            <span className="truncate">{item.title || "Sem título"}</span>
            {item.page !== null ? (
              <span className="shrink-0 text-[11px] text-muted-foreground tabular-nums">
                {item.page}
              </span>
            ) : null}
          </button>
          {item.children.length > 0 ? (
            <OutlineTree items={item.children} depth={depth + 1} onSelect={onSelect} />
          ) : null}
        </li>
      ))}
    </ul>
  );
}

/**
 * Built-in MuPDF viewer used identically as a full-page tool (`variant="page"`)
 * and inside the resizable side panel (`variant="panel"`).
 */
export function PdfViewer({
  path,
  initialPage,
  variant = "page",
  onBack,
  onOpenOther,
  onAskFolio,
  onPageChange,
  onExpandFullScreen,
  onClose,
}: PdfViewerProps) {
  const { say, playSound } = useFolio();
  const { rememberPdf } = usePdfReader();
  const isPanel = variant === "panel";
  const { fileName } = splitPath(path);

  const rootRef = useRef<HTMLDivElement>(null);
  const scrollerRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);

  const [openState, setOpenState] = useState<OpenState>({ status: "loading" });
  const [reloadSeq, setReloadSeq] = useState(0);
  const [changedOnDisk, setChangedOnDisk] = useState(false);

  const [zoom, setZoom] = useState<ZoomMode>({ kind: "fit" });
  const [viewportWidth, setViewportWidth] = useState(isPanel ? 460 : 880);
  const [currentPage, setCurrentPage] = useState(initialPage ?? 1);
  const [pageField, setPageField] = useState(String(initialPage ?? 1));
  const [outlineOpen, setOutlineOpen] = useState(false);

  // Search state
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searching, setSearching] = useState(false);
  const [searchResults, setSearchResults] = useState<PageSearchHits[]>([]);
  const [activeHitIdx, setActiveHitIdx] = useState(-1);

  // Rendered page Blob URLs & extracted text lines (bounded LRU caches).
  const [renderedUrls, setRenderedUrls] = useState<Map<number, string>>(() => new Map());
  const [textByPage, setTextByPage] = useState<Map<number, TextLine[]>>(() => new Map());

  const imageCacheRef = useRef<BoundedLruCache<string> | null>(null);
  if (!imageCacheRef.current) {
    imageCacheRef.current = new BoundedLruCache<string>(PAGE_IMAGE_CACHE_LIMIT, (_key, url) => {
      URL.revokeObjectURL(url);
    });
  }
  const textCacheRef = useRef<BoundedLruCache<TextLine[]> | null>(null);
  if (!textCacheRef.current) {
    textCacheRef.current = new BoundedLruCache<TextLine[]>(PAGE_TEXT_CACHE_LIMIT);
  }
  const renderQueueRef = useRef<RenderQueue<string> | null>(null);
  if (!renderQueueRef.current) {
    renderQueueRef.current = new RenderQueue<string>(RENDER_CONCURRENCY);
  }
  const textInFlightRef = useRef<Set<string>>(new Set());

  const docIdRef = useRef<string | null>(null);
  const resumePageRef = useRef<number | undefined>(initialPage);

  // Track open document ID cleanly so unmount / path change / reload always closes it.
  const closeCurrentHandle = useCallback(() => {
    const id = docIdRef.current;
    docIdRef.current = null;
    if (id) {
      void pdfViewClose(id).catch(() => {});
    }
  }, []);

  const clearCaches = useCallback(() => {
    renderQueueRef.current!.reset();
    imageCacheRef.current!.clear();
    textCacheRef.current!.clear();
    textInFlightRef.current.clear();
    setRenderedUrls(new Map());
    setTextByPage(new Map());
  }, []);

  const openDocumentWith = useCallback(
    async (password: string | null, isRetry = false) => {
      if (isRetry) {
        setOpenState((prev) =>
          prev.status === "locked" ? { ...prev, submitting: true, error: null } : prev,
        );
      } else {
        closeCurrentHandle();
        clearCaches();
        setChangedOnDisk(false);
        setSearchResults([]);
        setActiveHitIdx(-1);
        setOpenState({ status: "loading" });
      }

      try {
        const info = await pdfViewOpen(path, password);
        closeCurrentHandle();
        clearCaches();
        docIdRef.current = info.id;
        setChangedOnDisk(false);
        setOpenState({ status: "ready", info });
        rememberPdf(path, info.pages.length);
      } catch (err) {
        const parsed = parsePdfToolError(err);
        if (parsed.code === "encrypted") {
          setOpenState({ status: "locked", error: null, submitting: false });
          return;
        }
        if (parsed.code === "wrong_password") {
          setOpenState({
            status: "locked",
            error: "Senha incorreta. Tente de novo.",
            submitting: false,
          });
          return;
        }
        setOpenState({ status: "error", error: parsed });
      }
    },
    [clearCaches, closeCurrentHandle, path, rememberPdf],
  );

  // Open on path or reload trigger; always close handle and revoke Blob URLs on cleanup.
  useEffect(() => {
    let active = true;
    resumePageRef.current = initialPage;
    setCurrentPage(initialPage ?? 1);
    setPageField(String(initialPage ?? 1));

    const run = async () => {
      closeCurrentHandle();
      clearCaches();
      setChangedOnDisk(false);
      setSearchResults([]);
      setActiveHitIdx(-1);
      setOpenState({ status: "loading" });

      try {
        const info = await pdfViewOpen(path, null);
        if (!active) {
          void pdfViewClose(info.id).catch(() => {});
          return;
        }
        docIdRef.current = info.id;
        setOpenState({ status: "ready", info });
        rememberPdf(path, info.pages.length);
      } catch (err) {
        if (!active) return;
        const parsed = parsePdfToolError(err);
        if (parsed.code === "encrypted") {
          setOpenState({ status: "locked", error: null, submitting: false });
          return;
        }
        setOpenState({ status: "error", error: parsed });
      }
    };

    void run();

    return () => {
      active = false;
      closeCurrentHandle();
      clearCaches();
    };
  }, [clearCaches, closeCurrentHandle, initialPage, path, reloadSeq, rememberPdf]);

  // Focus root in panel mode when opened so Esc closes cleanly.
  useEffect(() => {
    if (isPanel) {
      rootRef.current?.focus({ preventScroll: true });
    }
  }, [isPanel, path]);

  // Notice when the file changed on disk (on focus, visibility, and gentle interval).
  const docId = openState.status === "ready" ? openState.info.id : null;
  useEffect(() => {
    if (!docId) return;
    let cancelled = false;
    const check = () => {
      if (typeof document !== "undefined" && document.hidden) return;
      void pdfViewCheckChanged(docId)
        .then((changed) => {
          if (!cancelled && changed) setChangedOnDisk(true);
        })
        .catch(() => {});
    };

    const timer = window.setInterval(check, DISK_CHECK_INTERVAL_MS);
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, [docId]);

  // Observe scroll viewport width for fit-width scaling.
  useEffect(() => {
    const el = scrollerRef.current;
    if (!el) return;
    const update = () => {
      if (el.clientWidth > 0) setViewportWidth(Math.floor(el.clientWidth));
    };
    update();
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, [openState.status, outlineOpen]);

  const pages: readonly PageSize[] = openState.status === "ready" ? openState.info.pages : [];
  const isReady = openState.status === "ready";
  useEffect(() => {
    if (isReady) onPageChange?.(path, currentPage);
  }, [currentPage, isReady, onPageChange, path]);

  const outline: readonly OutlineItem[] = openState.status === "ready" ? openState.info.outline : [];

  const scaleForPage = useCallback(
    (pageIndex: number): number =>
      computePageScale(pages[pageIndex], viewportWidth, zoom, isPanel ? 24 : 48),
    [isPanel, pages, viewportWidth, zoom],
  );

  const currentDisplayScale = useMemo(
    () => scaleForPage(Math.max(0, Math.min(pages.length - 1, currentPage - 1))),
    [currentPage, pages.length, scaleForPage],
  );

  const virtualizer = useVirtualizer({
    count: pages.length,
    getScrollElement: () => scrollerRef.current,
    estimateSize: useCallback(
      (index: number) => {
        const page = pages[index];
        if (!page) return 800;
        const scale = scaleForPage(index);
        return Math.round(page.height * scale) + PAGE_GAP_PX;
      },
      [pages, scaleForPage],
    ),
    overscan: 2,
  });

  // Re-measure virtualized rows whenever zoom or viewport width changes.
  useEffect(() => {
    renderQueueRef.current!.reset();
    virtualizer.measure();
  }, [viewportWidth, virtualizer, zoom]);

  // Jump to initialPage / resumePage once the document is ready.
  useEffect(() => {
    if (openState.status !== "ready" || pages.length === 0) return;
    const target = resumePageRef.current;
    if (target && target >= 1 && target <= pages.length) {
      resumePageRef.current = undefined;
      const clamped = Math.max(1, Math.min(pages.length, target));
      setCurrentPage(clamped);
      setPageField(String(clamped));
      requestAnimationFrame(() => {
        virtualizer.scrollToIndex(clamped - 1, { align: "start" });
      });
    }
  }, [openState.status, pages.length, virtualizer]);

  const virtualItems = virtualizer.getVirtualItems();

  // Keep current page indicator synced with visible virtual items.
  useEffect(() => {
    if (virtualItems.length === 0) return;
    const el = scrollerRef.current;
    const mid = el ? el.scrollTop + el.clientHeight * 0.35 : 0;
    let best = virtualItems[0];
    for (let i = 0; i < virtualItems.length; i += 1) {
      const item = virtualItems[i];
      if (item.start <= mid && item.end >= mid) {
        best = item;
        break;
      }
    }
    const pageNum = best.index + 1;
    setCurrentPage((prev) => {
      if (prev === pageNum) return prev;
      setPageField(String(pageNum));
      return pageNum;
    });
  }, [virtualItems]);

  // Schedule crisp HiDPI PNG renders and text extraction for visible pages, dropping stale jobs.
  useEffect(() => {
    if (!docId || virtualItems.length === 0) return;
    const dpr = typeof window !== "undefined" ? Math.min(window.devicePixelRatio || 1, 3) : 1;
    const activeKeys = new Set<string>();

    for (let i = 0; i < virtualItems.length; i += 1) {
      const idx = virtualItems[i].index;
      const page = idx + 1;
      const displayScale = scaleForPage(idx);
      const renderScale = displayScale * dpr;
      const key = pageRenderKey(docId, page, renderScale);
      activeKeys.add(key);

      const cached = imageCacheRef.current!.get(key);
      if (cached) {
        setRenderedUrls((prev) => {
          if (prev.get(page) === cached) return prev;
          const next = new Map(prev);
          next.set(page, cached);
          return next;
        });
      } else {
        renderQueueRef.current!.enqueue({
          key,
          run: async () => {
            const bytes = await pdfViewRender(docId, page, renderScale);
            const blob = new Blob([bytes], { type: "image/png" });
            return URL.createObjectURL(blob);
          },
          onResult: (url) => {
            imageCacheRef.current!.set(key, url);
            setRenderedUrls((prev) => {
              const next = new Map(prev);
              next.set(page, url);
              return next;
            });
          },
          onDiscard: (url) => {
            URL.revokeObjectURL(url);
          },
        });
      }

      // Lazy reading-order text layer for visible pages.
      const textKey = `${docId}:${page}`;
      const cachedText = textCacheRef.current!.get(textKey);
      if (cachedText) {
        setTextByPage((prev) => {
          if (prev.get(page) === cachedText) return prev;
          const next = new Map(prev);
          next.set(page, cachedText);
          return next;
        });
      } else if (!textInFlightRef.current.has(textKey)) {
        textInFlightRef.current.add(textKey);
        void pdfViewText(docId, page)
          .then((lines) => {
            if (docIdRef.current !== docId) return;
            textCacheRef.current!.set(textKey, lines);
            setTextByPage((prev) => {
              const next = new Map(prev);
              next.set(page, lines);
              return next;
            });
          })
          .catch(() => {
            // Text extraction is non-fatal; the rendered page remains visible.
          })
          .finally(() => {
            textInFlightRef.current.delete(textKey);
          });
      }
    }

    renderQueueRef.current!.prune((key) => activeKeys.has(key));
  }, [docId, scaleForPage, virtualItems]);

  // Search execution (debounced).
  const flatHits: FlatSearchHit[] = useMemo(
    () => flattenSearchHits(searchResults),
    [searchResults],
  );

  const hitsByPage = useMemo(() => {
    const map = new Map<number, { boxes: Rect[]; isActive: boolean }[]>();
    for (let i = 0; i < flatHits.length; i += 1) {
      const hit = flatHits[i];
      const bucket = map.get(hit.page) ?? [];
      bucket.push({ boxes: hit.boxes, isActive: i === activeHitIdx });
      map.set(hit.page, bucket);
    }
    return map;
  }, [activeHitIdx, flatHits]);

  const jumpToPage = useCallback(
    (page: number) => {
      if (pages.length === 0) return;
      const clamped = Math.max(1, Math.min(pages.length, page));
      setCurrentPage(clamped);
      setPageField(String(clamped));
      virtualizer.scrollToIndex(clamped - 1, { align: "start" });
    },
    [pages.length, virtualizer],
  );

  useEffect(() => {
    if (!docId || !searchOpen) return;
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      setSearchResults([]);
      setActiveHitIdx(-1);
      setSearching(false);
      return;
    }

    let cancelled = false;
    setSearching(true);
    const timer = window.setTimeout(() => {
      void pdfViewSearch(docId, trimmed)
        .then((hits) => {
          if (cancelled) return;
          setSearchResults(hits);
          const flattened = flattenSearchHits(hits);
          if (flattened.length > 0) {
            setActiveHitIdx(0);
            jumpToPage(flattened[0].page);
          } else {
            setActiveHitIdx(-1);
          }
        })
        .catch(() => {
          if (!cancelled) {
            setSearchResults([]);
            setActiveHitIdx(-1);
          }
        })
        .finally(() => {
          if (!cancelled) setSearching(false);
        });
    }, 180);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [docId, jumpToPage, searchOpen, searchQuery]);

  const stepSearch = useCallback(
    (delta: 1 | -1) => {
      if (flatHits.length === 0) return;
      const next = wrapSearchIndex(activeHitIdx, delta, flatHits.length);
      setActiveHitIdx(next);
      jumpToPage(flatHits[next].page);
    },
    [activeHitIdx, flatHits, jumpToPage],
  );

  const handleOpenExternalLink = useCallback(
    (url: string) => {
      void openExternal(url).catch((err) => {
        say({
          tone: "error",
          text: "Não consegui abrir esse link.",
          detail: err instanceof Error ? err.message : String(err),
        });
      });
    },
    [say],
  );

  const handlePageSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const parsed = parsePageInput(pageField, pages.length);
    if (parsed !== null) {
      jumpToPage(parsed);
    } else {
      setPageField(String(currentPage));
    }
  };

  const handleReload = () => {
    playSound("click");
    resumePageRef.current = currentPage;
    setReloadSeq((n) => n + 1);
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const mod = e.ctrlKey || e.metaKey;
    const target = e.target as HTMLElement | null;
    const inInput =
      target?.tagName === "INPUT" ||
      target?.tagName === "TEXTAREA" ||
      target?.isContentEditable;

    if (mod && e.key.toLowerCase() === "f") {
      e.preventDefault();
      e.stopPropagation();
      setSearchOpen(true);
      requestAnimationFrame(() => searchInputRef.current?.focus());
      return;
    }

    if (e.key === "Escape" && searchOpen) {
      e.preventDefault();
      e.stopPropagation();
      setSearchOpen(false);
      setSearchQuery("");
      setSearchResults([]);
      setActiveHitIdx(-1);
      rootRef.current?.focus({ preventScroll: true });
      return;
    }

    if (mod && (e.key === "+" || e.key === "=")) {
      e.preventDefault();
      setZoom({ kind: "fixed", scale: stepZoom(currentDisplayScale, 1) });
      return;
    }
    if (mod && e.key === "-") {
      e.preventDefault();
      setZoom({ kind: "fixed", scale: stepZoom(currentDisplayScale, -1) });
      return;
    }
    if (mod && e.key === "0") {
      e.preventDefault();
      setZoom({ kind: "fit" });
      return;
    }

    if (inInput || openState.status !== "ready") return;

    if (e.key === "PageDown") {
      e.preventDefault();
      jumpToPage(currentPage + 1);
    } else if (e.key === "PageUp") {
      e.preventDefault();
      jumpToPage(currentPage - 1);
    } else if (e.key === "Home") {
      e.preventDefault();
      jumpToPage(1);
    } else if (e.key === "End") {
      e.preventDefault();
      jumpToPage(pages.length);
    }
  };

  const handleOpenSystem = async () => {
    playSound("click");
    try {
      await openPdf(path);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir esse PDF no visualizador do sistema.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const handleReveal = async () => {
    playSound("click");
    try {
      await revealFile(path);
    } catch (err) {
      say({
        tone: "error",
        text: "Não consegui abrir a pasta desse arquivo.",
        detail: err instanceof Error ? err.message : String(err),
      });
    }
  };

  const zoomPercent = `${Math.round(currentDisplayScale * 100)}%`;

  return (
    <div
      ref={rootRef}
      tabIndex={-1}
      onKeyDown={handleKeyDown}
      data-testid="pdf-viewer"
      data-variant={variant}
      className={cn(
        "@container flex flex-col overflow-hidden bg-background outline-none",
        isPanel ? "h-full" : "h-svh",
      )}
    >
      {/* Top toolbar */}
      <header
        className={cn(
          "flex h-13 shrink-0 items-center gap-1.5 border-b border-border/60 bg-background pr-3",
          isPanel ? "pl-3" : "pl-12",
        )}
      >
        {!isPanel && onBack ? (
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="shrink-0 text-muted-foreground"
              onClick={onBack}
            >
              <ArrowLeft />
              <span className="hidden sm:inline">Voltar</span>
            </Button>
          </AnimateIcon>
        ) : null}

        <FileText className="size-4 shrink-0 text-primary" aria-hidden="true" />
        <span
          className="min-w-12 flex-1 truncate text-[13px] font-medium"
          title={path}
        >
          {fileName || path}
        </span>

        {openState.status === "ready" ? (
          <div className="flex shrink-0 items-center gap-1">
            {/* Page navigator */}
            <div className="flex items-center gap-0.5 rounded-lg border border-border/70 bg-muted/40 px-1 py-0.5">
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                disabled={currentPage <= 1}
                aria-label="Página anterior"
                onClick={() => jumpToPage(currentPage - 1)}
              >
                <ChevronLeft className="size-3.5" />
              </Button>
              <form onSubmit={handlePageSubmit} className="flex items-center gap-1">
                <input
                  type="text"
                  inputMode="numeric"
                  aria-label="Ir para página"
                  value={pageField}
                  onChange={(e) => setPageField(e.currentTarget.value)}
                  onBlur={() => setPageField(String(currentPage))}
                  className="w-10 rounded bg-transparent px-1 text-center text-xs font-medium tabular-nums outline-none focus:bg-background focus:ring-1 focus:ring-ring"
                />
                <span className="pr-1 text-xs text-muted-foreground tabular-nums">
                  / {formatCount(pages.length)}
                </span>
              </form>
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                disabled={currentPage >= pages.length}
                aria-label="Próxima página"
                onClick={() => jumpToPage(currentPage + 1)}
              >
                <ChevronRight className="size-3.5" />
              </Button>
            </div>

            {/* Zoom controls */}
            <div className="hidden items-center gap-0.5 rounded-lg border border-border/70 bg-muted/40 px-1 py-0.5 @[520px]:flex">
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label="Diminuir zoom"
                onClick={() =>
                  setZoom({ kind: "fixed", scale: stepZoom(currentDisplayScale, -1) })
                }
              >
                <Minus className="size-3.5" />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="xs"
                title={
                  zoom.kind === "fit"
                    ? "Ajustado à largura (clique para 100%)"
                    : "Ajustar à largura"
                }
                aria-label="Alternar ajuste de zoom"
                onClick={() =>
                  setZoom((prev) =>
                    prev.kind === "fit" ? { kind: "fixed", scale: 1.0 } : { kind: "fit" },
                  )
                }
                className="min-w-12 px-1.5 text-xs tabular-nums"
              >
                {zoom.kind === "fit" ? `Largura` : zoomPercent}
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label="Aumentar zoom"
                onClick={() =>
                  setZoom({ kind: "fixed", scale: stepZoom(currentDisplayScale, 1) })
                }
              >
                <Plus className="size-3.5" />
              </Button>
            </div>

            {/* Search button */}
            <Button
              type="button"
              variant={searchOpen ? "secondary" : "ghost"}
              size="icon-sm"
              aria-label="Buscar no PDF"
              aria-pressed={searchOpen}
              title="Buscar (Ctrl+F)"
              onClick={() => {
                setSearchOpen((prev) => {
                  const next = !prev;
                  if (next) requestAnimationFrame(() => searchInputRef.current?.focus());
                  else {
                    setSearchQuery("");
                    setSearchResults([]);
                    setActiveHitIdx(-1);
                  }
                  return next;
                });
              }}
            >
              <SearchIcon className="size-4" />
            </Button>

            {/* Outline button when bookmarks exist */}
            {outline.length > 0 ? (
              <Button
                type="button"
                variant={outlineOpen ? "secondary" : "ghost"}
                size="icon-sm"
                aria-label="Sumário"
                aria-pressed={outlineOpen}
                title="Sumário"
                onClick={() => setOutlineOpen((v) => !v)}
              >
                <ListTree className="size-4" />
              </Button>
            ) : null}
          </div>
        ) : null}

        {!isPanel && onOpenOther ? (
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="shrink-0 text-muted-foreground"
              aria-label="Abrir outro PDF"
              title="Abrir outro PDF"
              onClick={onOpenOther}
            >
              <FolderOpen />
            </Button>
          </AnimateIcon>
        ) : null}

        {!isPanel ? (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            className="hidden shrink-0 text-muted-foreground md:inline-flex"
            aria-label="Abrir no visualizador do sistema"
            title="Abrir no visualizador do sistema"
            onClick={() => void handleOpenSystem()}
          >
            <ExternalLinkIcon className="size-4" />
          </Button>
        ) : null}

        {onAskFolio ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="panel-ask-folio"
            className="shrink-0 text-primary hover:bg-primary/10 hover:text-primary"
            aria-label="Perguntar ao Folio"
            title="Perguntar ao Folio sobre este PDF"
            onClick={onAskFolio}
          >
            <MessageCircle className="size-4" />
            <span className="sr-only @[620px]:not-sr-only">Perguntar ao Folio</span>
          </Button>
        ) : null}

        {isPanel && onExpandFullScreen ? (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            className="shrink-0 text-muted-foreground"
            aria-label="Abrir em tela cheia"
            title="Abrir em tela cheia"
            onClick={() => {
              playSound("click");
              onExpandFullScreen(currentPage);
            }}
          >
            <Maximize2 className="size-4" />
          </Button>
        ) : null}

        {isPanel && onClose ? (
          <AnimateIcon animateOnHover asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              className="shrink-0 text-muted-foreground"
              aria-label="Fechar painel"
              title="Fechar painel (Esc)"
              onClick={onClose}
            >
              <X />
            </Button>
          </AnimateIcon>
        ) : null}
      </header>

      {/* File changed on disk notice */}
      {changedOnDisk && openState.status === "ready" ? (
        <div
          role="status"
          data-testid="pdf-changed-banner"
          className="flex shrink-0 items-center justify-between gap-3 border-b border-warning/40 bg-warning/10 px-4 py-2 text-xs"
        >
          <span className="font-medium text-foreground">
            Esse arquivo mudou no disco desde que você abriu.
          </span>
          <div className="flex shrink-0 items-center gap-1.5">
            <Button type="button" size="xs" variant="outline" onClick={handleReload}>
              <RefreshCw className="size-3" />
              Recarregar
            </Button>
            <Button
              type="button"
              size="icon-xs"
              variant="ghost"
              aria-label="Dispensar aviso"
              onClick={() => setChangedOnDisk(false)}
            >
              <X size={14} />
            </Button>
          </div>
        </div>
      ) : null}

      {/* Search bar */}
      {searchOpen && openState.status === "ready" ? (
        <div
          data-testid="pdf-search-bar"
          className="flex shrink-0 flex-wrap items-center gap-2 border-b border-border/60 bg-muted/35 px-3 py-2"
        >
          <div className="relative min-w-44 flex-1">
            <SearchIcon
              className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
              aria-hidden="true"
            />
            <Input
              ref={searchInputRef}
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  stepSearch(e.shiftKey ? -1 : 1);
                }
              }}
              placeholder="Buscar texto no PDF…"
              aria-label="Buscar texto no PDF"
              className="h-8 pl-8 text-xs"
            />
          </div>
          <span className="text-xs text-muted-foreground tabular-nums">
            {searching
              ? "Buscando…"
              : !searchQuery.trim()
                ? ""
                : flatHits.length === 0
                  ? "Nenhum resultado"
                  : `${formatCount(activeHitIdx + 1)} de ${formatCount(flatHits.length)}`}
          </span>
          <div className="flex items-center gap-0.5">
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              disabled={flatHits.length === 0}
              aria-label="Resultado anterior"
              onClick={() => stepSearch(-1)}
            >
              <ChevronUp className="size-4" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              disabled={flatHits.length === 0}
              aria-label="Próximo resultado"
              onClick={() => stepSearch(1)}
            >
              <ChevronDown className="size-4" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              aria-label="Fechar busca"
              onClick={() => {
                setSearchOpen(false);
                setSearchQuery("");
                setSearchResults([]);
                setActiveHitIdx(-1);
              }}
            >
              <X size={14} />
            </Button>
          </div>
        </div>
      ) : null}

      {/* Main body */}
      {openState.status === "loading" ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-4 p-8">
          <Skeleton className="h-[520px] w-full max-w-[420px] rounded-xl" />
          <p className="text-sm text-muted-foreground">Abrindo PDF…</p>
        </div>
      ) : openState.status === "locked" ? (
        <div className="flex flex-1 items-center justify-center overflow-y-auto p-6">
          <PasswordPrompt
            mode="locked"
            fileName={fileName || path}
            error={openState.error}
            busy={openState.submitting}
            compact={isPanel}
            onSubmit={(pwd) => openDocumentWith(pwd, true)}
            onCancel={isPanel ? onClose : onBack}
            cancelLabel={isPanel ? "Fechar" : "Voltar"}
          />
        </div>
      ) : openState.status === "error" ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-4 p-8 text-center">
          <span className="grid size-12 place-items-center rounded-2xl bg-destructive/12 text-destructive">
            <CircleAlert className="size-6" aria-hidden="true" />
          </span>
          <div className="max-w-sm">
            <h2 className="font-heading text-xl font-semibold tracking-tight">
              Não consegui abrir esse PDF
            </h2>
            <p className="mt-1 text-sm text-pretty text-muted-foreground">
              {formatPdfToolError(openState.error).text}
            </p>
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2">
            <Button type="button" variant="outline" onClick={handleReload}>
              <RefreshCw className="size-4" />
              Tentar de novo
            </Button>
            <Button type="button" variant="ghost" onClick={() => void handleReveal()}>
              Mostrar na pasta
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 overflow-hidden">
          {outlineOpen && outline.length > 0 ? (
            <aside
              aria-label="Sumário do PDF"
              className="w-60 shrink-0 overflow-y-auto border-r border-border/60 bg-muted/20 p-3"
            >
              <p className="mb-2 px-2 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                Sumário
              </p>
              <OutlineTree items={outline} onSelect={jumpToPage} />
            </aside>
          ) : null}

          <div
            ref={scrollerRef}
            data-testid="pdf-viewer-scroll"
            className="flex-1 overflow-auto bg-muted/35"
          >
            <div
              className="relative mx-auto w-full"
              style={{
                height: `${virtualizer.getTotalSize() + PAGE_GAP_PX}px`,
              }}
            >
              {virtualItems.map((item) => {
                const page = item.index + 1;
                const size = pages[item.index];
                const scale = scaleForPage(item.index);
                const widthPx = Math.round(size.width * scale);
                const heightPx = Math.round(size.height * scale);
                const imgUrl = renderedUrls.get(page);
                const textLines = textByPage.get(page);
                const pageHits = hitsByPage.get(page) ?? [];

                return (
                  <div
                    key={item.key}
                    data-page={page}
                    className="absolute top-0 left-0 flex w-full justify-center"
                    style={{
                      transform: `translateY(${item.start + PAGE_GAP_PX / 2}px)`,
                      height: `${heightPx}px`,
                    }}
                  >
                    <div
                      className="relative overflow-hidden rounded-md bg-white shadow-sm ring-1 ring-border/70"
                      style={{ width: `${widthPx}px`, height: `${heightPx}px` }}
                    >
                      {imgUrl ? (
                        <img
                          src={imgUrl}
                          alt={`Página ${page} de ${pages.length}`}
                          draggable={false}
                          className="block h-full w-full select-none"
                        />
                      ) : (
                        <div className="grid h-full w-full place-items-center bg-card text-xs text-muted-foreground tabular-nums">
                          Carregando página {page}…
                        </div>
                      )}

                      {pageHits.length > 0 ? (
                        <PageHighlights hits={pageHits} scale={scale} />
                      ) : null}

                      {textLines && textLines.length > 0 ? (
                        <PageTextLayer
                          lines={textLines}
                          scale={scale}
                          onOpenLink={handleOpenExternalLink}
                        />
                      ) : null}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
