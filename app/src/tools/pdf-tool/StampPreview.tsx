import { useEffect, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, CircleAlert, LoaderCircle } from "lucide-react";

import { pdfViewPreview } from "@/api";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { formatCount } from "@/tools/merge-pdf/copy";
import { formatPdfToolError, parsePdfToolError } from "./errors";
import type { PageSize, PdfToolError, StampInput } from "./types";

const PREVIEW_DEBOUNCE_MS = 160;

export interface StampPreviewProps {
  /** Open `PdfView` handle id. */
  docId: string;
  /** Document pages (used for page bounds and aspect ratio). */
  pages: readonly PageSize[];
  /** Current 1-based page being previewed. */
  page: number;
  onPageChange: (page: number) => void;
  /** Stamp config to pass directly to Rust `folio_pdf::preview`, or `null` when incomplete. */
  stamp: StampInput | null;
  /** Optional message when `stamp` is `null` (e.g. image not chosen yet). */
  emptyHint?: string;
  /** Called with the latest preview error (e.g. `unsupported_text` or `invalid_image`) or `null`. */
  onErrorChange?: (error: PdfToolError | null) => void;
  className?: string;
}

/**
 * Live real-page preview backed by Rust's `folio_pdf::preview` over binary IPC.
 * Debounces rapid slider/input changes, drops stale out-of-order responses,
 * and revokes every Blob URL cleanly.
 */
export function StampPreview({
  docId,
  pages,
  page,
  onPageChange,
  stamp,
  emptyHint = "Preencha as opções ao lado para ver a prévia.",
  onErrorChange,
  className,
}: StampPreviewProps) {
  const frameRef = useRef<HTMLDivElement>(null);
  const [frameWidth, setFrameWidth] = useState(460);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<PdfToolError | null>(null);

  const urlRef = useRef<string | null>(null);
  const reqIdRef = useRef(0);
  const onErrorChangeRef = useRef(onErrorChange);
  onErrorChangeRef.current = onErrorChange;

  const replaceUrl = (next: string | null) => {
    const prev = urlRef.current;
    urlRef.current = next;
    if (prev && prev !== next) URL.revokeObjectURL(prev);
    setPreviewUrl(next);
  };

  useEffect(() => {
    return () => {
      if (urlRef.current) {
        URL.revokeObjectURL(urlRef.current);
        urlRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    const el = frameRef.current;
    if (!el) return;
    const measure = () => {
      if (el.clientWidth > 0) setFrameWidth(Math.floor(el.clientWidth));
    };
    measure();
    const obs = new ResizeObserver(measure);
    obs.observe(el);
    return () => obs.disconnect();
  }, []);

  const clampedPage = Math.max(1, Math.min(Math.max(1, pages.length), page));
  const pageSize = pages[clampedPage - 1] ?? { width: 595, height: 842 };
  const stampKey = stamp ? JSON.stringify(stamp) : "";

  useEffect(() => {
    if (!docId || !stamp || pages.length === 0) {
      reqIdRef.current += 1;
      setLoading(false);
      setError(null);
      onErrorChangeRef.current?.(null);
      replaceUrl(null);
      return;
    }

    const reqId = ++reqIdRef.current;
    setLoading(true);

    const timer = window.setTimeout(() => {
      const dpr = typeof window !== "undefined" ? Math.min(window.devicePixelRatio || 1, 2.5) : 1;
      const targetPx = Math.max(320, Math.min(1400, Math.round((frameWidth - 32) * dpr)));
      const scale = Math.max(0.3, Math.min(3.0, targetPx / Math.max(pageSize.width, 1)));

      void pdfViewPreview(docId, clampedPage, scale, stamp)
        .then((bytes) => {
          const blob = new Blob([bytes], { type: "image/png" });
          const url = URL.createObjectURL(blob);
          if (reqId !== reqIdRef.current) {
            URL.revokeObjectURL(url);
            return;
          }
          setError(null);
          onErrorChangeRef.current?.(null);
          replaceUrl(url);
          setLoading(false);
        })
        .catch((err) => {
          if (reqId !== reqIdRef.current) return;
          const parsed = parsePdfToolError(err);
          setError(parsed);
          onErrorChangeRef.current?.(parsed);
          setLoading(false);
        });
    }, PREVIEW_DEBOUNCE_MS);

    return () => {
      window.clearTimeout(timer);
    };
    // `stampKey` captures all fields of `stamp` cleanly without spurious re-runs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [clampedPage, docId, frameWidth, pageSize.width, pages.length, stampKey]);

  const total = pages.length;

  return (
    <div
      data-testid="stamp-preview"
      className={cn("flex flex-col gap-3 rounded-2xl border bg-card p-4 shadow-xs", className)}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <h2 className="text-sm font-semibold">Prévia da página</h2>
          {loading ? (
            <LoaderCircle
              className="size-3.5 animate-spin text-muted-foreground motion-reduce:animate-none"
              aria-label="Atualizando prévia"
            />
          ) : null}
        </div>
        {total > 1 ? (
          <div className="flex items-center gap-1 rounded-lg border border-border/70 bg-muted/40 px-1 py-0.5">
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              disabled={clampedPage <= 1}
              aria-label="Página anterior na prévia"
              onClick={() => onPageChange(clampedPage - 1)}
            >
              <ChevronLeft className="size-3.5" />
            </Button>
            <span className="px-1.5 text-xs font-medium tabular-nums">
              Página {formatCount(clampedPage)} de {formatCount(total)}
            </span>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              disabled={clampedPage >= total}
              aria-label="Próxima página na prévia"
              onClick={() => onPageChange(clampedPage + 1)}
            >
              <ChevronRight className="size-3.5" />
            </Button>
          </div>
        ) : (
          <span className="text-xs text-muted-foreground">Página 1 de 1</span>
        )}
      </div>

      <div
        ref={frameRef}
        className="relative grid min-h-[380px] place-items-center overflow-hidden rounded-xl border bg-muted/40 p-4"
      >
        {previewUrl ? (
          <img
            src={previewUrl}
            alt={`Prévia da página ${clampedPage}`}
            draggable={false}
            data-testid="stamp-preview-image"
            className={cn(
              "max-h-[620px] w-auto max-w-full rounded-md bg-white shadow-sm ring-1 ring-border/70 transition-opacity",
              loading && "opacity-75",
            )}
          />
        ) : !stamp ? (
          <p className="max-w-xs text-center text-sm text-muted-foreground">{emptyHint}</p>
        ) : error ? (
          <div className="flex max-w-sm flex-col items-center gap-2 text-center">
            <CircleAlert className="size-6 text-destructive" aria-hidden="true" />
            <p className="text-sm font-medium text-foreground">
              {formatPdfToolError(error).text}
            </p>
          </div>
        ) : (
          <div
            className="w-64 animate-pulse rounded-md bg-muted motion-reduce:animate-none"
            style={{
              aspectRatio: `${Math.max(pageSize.width, 1)} / ${Math.max(pageSize.height, 1)}`,
            }}
          />
        )}
      </div>

      {error && previewUrl ? (
        <p role="alert" data-testid="stamp-preview-error" className="text-xs font-medium text-destructive">
          {formatPdfToolError(error).text}
        </p>
      ) : null}
    </div>
  );
}
