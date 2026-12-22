import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";

import { pdfViewRender } from "@/api";
import { cn } from "@/lib/utils";
import { BoundedLruCache, pageRenderKey, RenderQueue } from "./page-cache";
import type { PageSize } from "./types";

const THUMB_CACHE_LIMIT = 64;
const THUMB_CONCURRENCY = 2;
const ROW_GAP_PX = 12;

export type ThumbnailBadgeTone =
  | "primary"
  | "muted"
  | "part-1"
  | "part-2"
  | "part-3"
  | "part-4"
  | "part-5";

export interface ThumbnailBadge {
  label: string;
  tone?: ThumbnailBadgeTone;
}

const BADGE_TONE_CLASS: Record<ThumbnailBadgeTone, string> = {
  primary: "bg-primary text-primary-foreground",
  muted: "bg-muted/95 text-muted-foreground",
  // Distinct, equally strong high-contrast (>= 4.5:1) part badges in both themes.
  "part-1": "bg-[oklch(0.55_0.185_36)] text-white dark:bg-[oklch(0.7_0.17_40)] dark:text-[#1a1513]",
  "part-2": "bg-[oklch(0.47_0.15_255)] text-white dark:bg-[oklch(0.7_0.14_250)] dark:text-[#101520]",
  "part-3": "bg-[oklch(0.44_0.13_155)] text-white dark:bg-[oklch(0.72_0.14_155)] dark:text-[#0f1a14]",
  "part-4": "bg-[oklch(0.47_0.16_312)] text-white dark:bg-[oklch(0.72_0.15_312)] dark:text-[#1a1120]",
  "part-5": "bg-[oklch(0.48_0.14_70)] text-white dark:bg-[oklch(0.77_0.15_75)] dark:text-[#1c160b]",
};

export interface PdfThumbnailGridProps {
  /** Open `PdfView` handle id from `pdfViewOpen`. */
  docId: string;
  /** Page dimensions in PDF points (1-based index = array index + 1). */
  pages: readonly PageSize[];
  /** 1-based pages currently selected/included. */
  selectedPages?: ReadonlySet<number>;
  /** Optional pill badge shown on specific 1-based pages (e.g. split part or rotation). */
  pageBadges?: ReadonlyMap<number, ThumbnailBadge>;
  /** Optional clockwise visual rotation in degrees (`0 | 90 | 180 | 270`) per 1-based page. */
  pageRotations?: ReadonlyMap<number, number>;
  /** Called when the user clicks a thumbnail card. */
  onPageClick?: (page: number, event: MouseEvent<HTMLButtonElement>) => void;
  /** Optional extra overlay for upcoming tools (rotate, organize, drag handles). */
  renderOverlay?: (page: number) => ReactNode;
  /** Minimum pixel width of one thumbnail column. Defaults to 132px. */
  minColumnWidth?: number;
  /** Scroll container height class. Defaults to `max-h-[540px]`. */
  maxHeightClass?: string;
  /** Accessible label for the grid region. */
  ariaLabel?: string;
  className?: string;
}

/**
 * Virtualized, bounded-cache thumbnail grid backed by `pdfViewRender` (binary IPC).
 * Stays smooth even on 1000-page PDFs and supports selection and custom overlays
 * for split, rotate and organize tools.
 */
export function PdfThumbnailGrid({
  docId,
  pages,
  selectedPages,
  pageBadges,
  pageRotations,
  onPageClick,
  renderOverlay,
  minColumnWidth = 132,
  maxHeightClass = "max-h-[540px]",
  ariaLabel = "Miniaturas das páginas",
  className,
}: PdfThumbnailGridProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [containerWidth, setContainerWidth] = useState(520);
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

  // Measure container width to pick column count cleanly.
  useEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    setContainerWidth(el.clientWidth || 520);
    const observer = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width ?? el.clientWidth;
      if (w > 0) setContainerWidth(Math.floor(w));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  // Reset cache and pending renders whenever the open document handle changes or unmounts.
  useEffect(() => {
    const queue = queueRef.current!;
    const cache = cacheRef.current!;
    queue.reset();
    cache.clear();
    setUrls(new Map());
    return () => {
      queue.reset();
      cache.clear();
    };
  }, [docId]);

  const columns = useMemo(() => {
    const inner = Math.max(120, containerWidth - 24);
    return Math.max(2, Math.floor((inner + ROW_GAP_PX) / (minColumnWidth + ROW_GAP_PX)));
  }, [containerWidth, minColumnWidth]);

  const cardWidth = useMemo(() => {
    const inner = Math.max(120, containerWidth - 24);
    return Math.max(96, Math.floor((inner - ROW_GAP_PX * (columns - 1)) / columns));
  }, [containerWidth, columns]);

  const rowCount = Math.ceil(pages.length / columns);
  const thumbFrameHeight = Math.round(cardWidth * 1.32);
  const rowHeight = thumbFrameHeight + 36 + ROW_GAP_PX;

  const virtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 2,
  });

  const virtualRows = virtualizer.getVirtualItems();

  const requestPage = useCallback(
    (page: number, size: PageSize) => {
      const dpr = typeof window !== "undefined" ? Math.min(window.devicePixelRatio || 1, 2) : 1;
      const maxPt = Math.max(size.width, size.height, 1);
      const targetPx = Math.max(140, Math.round(cardWidth * dpr));
      const scale = Math.min(2, Math.max(0.15, targetPx / maxPt));
      const key = pageRenderKey(docId, page, scale);

      const cached = cacheRef.current!.get(key);
      if (cached) {
        setUrls((prev) => {
          if (prev.get(page) === cached) return prev;
          const next = new Map(prev);
          next.set(page, cached);
          return next;
        });
        return;
      }

      queueRef.current!.enqueue({
        key,
        run: async () => {
          const bytes = await pdfViewRender(docId, page, scale);
          const blob = new Blob([bytes], { type: "image/png" });
          return URL.createObjectURL(blob);
        },
        onResult: (url) => {
          cacheRef.current!.set(key, url);
          setUrls((prev) => {
            const next = new Map(prev);
            next.set(page, url);
            return next;
          });
        },
        onDiscard: (url) => {
          URL.revokeObjectURL(url);
        },
      });
    },
    [cardWidth, docId],
  );

  // Schedule renders for visible virtual rows and drop queued jobs outside the window.
  useEffect(() => {
    if (pages.length === 0 || virtualRows.length === 0) return;
    const visiblePages = new Set<number>();
    for (let i = 0; i < virtualRows.length; i += 1) {
      const rowIndex = virtualRows[i].index;
      const startPage = rowIndex * columns + 1;
      const endPage = Math.min(pages.length, startPage + columns - 1);
      for (let p = startPage; p <= endPage; p += 1) {
        visiblePages.add(p);
      }
    }

    queueRef.current!.prune((key) => {
      const parts = key.split(":");
      const pageNum = Number(parts[1]);
      return visiblePages.has(pageNum);
    });

    for (const page of visiblePages) {
      const size = pages[page - 1];
      if (size) requestPage(page, size);
    }
  }, [columns, pages, requestPage, virtualRows]);

  return (
    <div
      ref={scrollRef}
      role="region"
      aria-label={ariaLabel}
      data-testid="pdf-thumbnail-grid"
      className={cn(
        "overflow-y-auto rounded-xl border bg-muted/35 p-3",
        maxHeightClass,
        className,
      )}
    >
      <div
        className="relative w-full"
        style={{ height: `${virtualizer.getTotalSize()}px` }}
      >
        {virtualRows.map((virtualRow) => {
          const startIdx = virtualRow.index * columns;
          const rowPages = pages.slice(startIdx, startIdx + columns);
          return (
            <div
              key={virtualRow.key}
              className="absolute top-0 left-0 grid w-full"
              style={{
                transform: `translateY(${virtualRow.start}px)`,
                gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                gap: `${ROW_GAP_PX}px`,
              }}
            >
              {rowPages.map((size, offset) => {
                const page = startIdx + offset + 1;
                const url = urls.get(page);
                const selected = selectedPages?.has(page) ?? false;
                const badge = pageBadges?.get(page);
                const rotation = pageRotations?.get(page) ?? 0;
                const interactive = Boolean(onPageClick);

                const content = (
                  <>
                    <div
                      className="relative grid w-full place-items-center overflow-hidden rounded-lg bg-background/90 ring-1 ring-border/70"
                      style={{ height: `${thumbFrameHeight}px` }}
                    >
                      {url ? (
                        <img
                          src={url}
                          alt={`Página ${page}`}
                          draggable={false}
                          style={
                            rotation
                              ? {
                                  transform: `rotate(${rotation}deg)${rotation % 180 !== 0 ? " scale(0.76)" : ""}`,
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
                      {badge ? (
                        <span
                          data-badge-tone={badge.tone ?? "primary"}
                          className={cn(
                            "absolute top-1.5 left-1.5 rounded-md px-1.5 py-0.5 text-[10px] font-semibold shadow-xs",
                            BADGE_TONE_CLASS[badge.tone ?? "primary"],
                          )}
                        >
                          {badge.label}
                        </span>
                      ) : null}
                      {renderOverlay ? renderOverlay(page) : null}
                    </div>
                    <span className="mt-1.5 text-xs font-medium text-muted-foreground tabular-nums">
                      Página {page}
                    </span>
                  </>
                );

                const cardClasses = cn(
                  "group flex flex-col items-center rounded-xl border p-2 text-center transition-colors outline-none",
                  selected
                    ? "border-primary bg-primary/[0.08] ring-2 ring-primary/30"
                    : "border-border/70 bg-card hover:border-foreground/20",
                  interactive &&
                    "cursor-pointer focus-visible:ring-3 focus-visible:ring-ring/50",
                );

                if (interactive) {
                  return (
                    <button
                      key={page}
                      type="button"
                      data-testid={`pdf-thumb-${page}`}
                      aria-pressed={selected}
                      onClick={(event) => onPageClick?.(page, event)}
                      className={cardClasses}
                    >
                      {content}
                    </button>
                  );
                }

                return (
                  <div key={page} data-testid={`pdf-thumb-${page}`} className={cardClasses}>
                    {content}
                  </div>
                );
              })}
            </div>
          );
        })}
      </div>
    </div>
  );
}
