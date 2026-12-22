import { splitPath } from "@/tools/merge-pdf/list";
import type { PageSearchHits, PageSize, Rect } from "@/tools/pdf-tool/types";

export const MIN_ZOOM = 0.5;
export const MAX_ZOOM = 4.0;
export const ZOOM_STEPS = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0] as const;

export type ZoomMode = { kind: "fit" } | { kind: "fixed"; scale: number };

export function clampZoom(scale: number): number {
  if (!Number.isFinite(scale)) return 1.0;
  return Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, Math.round(scale * 100) / 100));
}

/** Compute the CSS point-to-pixel scale for a page inside `containerWidth`. */
export function computePageScale(
  page: PageSize | undefined,
  containerWidth: number,
  zoom: ZoomMode,
  horizontalPadding = 40,
): number {
  if (zoom.kind === "fixed") return clampZoom(zoom.scale);
  const widthPt = Math.max(page?.width ?? 595, 1);
  const available = Math.max(containerWidth - horizontalPadding, 200);
  return clampZoom(available / widthPt);
}

/** Step zoom up or down cleanly through `ZOOM_STEPS`. */
export function stepZoom(currentScale: number, direction: 1 | -1): number {
  const epsilon = 0.02;
  if (direction > 0) {
    for (let i = 0; i < ZOOM_STEPS.length; i += 1) {
      if (ZOOM_STEPS[i] > currentScale + epsilon) return ZOOM_STEPS[i];
    }
    return MAX_ZOOM;
  }
  for (let i = ZOOM_STEPS.length - 1; i >= 0; i -= 1) {
    if (ZOOM_STEPS[i] < currentScale - epsilon) return ZOOM_STEPS[i];
  }
  return MIN_ZOOM;
}

/** Parse a 1-based page number input clamped to `1..=totalPages`, or null if invalid. */
export function parsePageInput(raw: string, totalPages: number): number | null {
  if (totalPages <= 0) return null;
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const parsed = Number.parseInt(trimmed, 10);
  if (!Number.isFinite(parsed) || parsed < 1) return null;
  return Math.min(totalPages, parsed);
}

export interface FlatSearchHit {
  page: number;
  hitIndex: number;
  boxes: Rect[];
}

/** Flatten per-page search results into reading-order navigable hits. */
export function flattenSearchHits(pages: readonly PageSearchHits[]): FlatSearchHit[] {
  const flat: FlatSearchHit[] = [];
  for (let i = 0; i < pages.length; i += 1) {
    const entry = pages[i];
    for (let j = 0; j < entry.hits.length; j += 1) {
      flat.push({ page: entry.page, hitIndex: j, boxes: entry.hits[j].boxes });
    }
  }
  return flat;
}

/** Wrap a search result cursor across `0..total-1`. */
export function wrapSearchIndex(current: number, delta: number, total: number): number {
  if (total <= 0) return -1;
  if (current < 0) return delta >= 0 ? 0 : total - 1;
  return (((current + delta) % total) + total) % total;
}

export type TextSegment =
  | { kind: "text"; value: string }
  | { kind: "link"; value: string; url: string };

const EXTERNAL_URL_RE = /\b(?:https?:\/\/[^\s<>()]+|mailto:[^\s<>()@]+@[^\s<>()]+)/gi;

function trimTrailingPunctuation(raw: string): string {
  let end = raw.length;
  while (end > 0 && /[.,;:!?)'"\]]/.test(raw[end - 1])) {
    end -= 1;
  }
  return raw.slice(0, end);
}

/**
 * Split plain PDF text into literal text and safe external links (`http`,
 * `https`, `mailto`). Never parses or produces HTML.
 */
export function splitTextSegments(text: string): TextSegment[] {
  if (!text) return [];
  const segments: TextSegment[] = [];
  let cursor = 0;
  EXTERNAL_URL_RE.lastIndex = 0;

  let match: RegExpExecArray | null;
  while ((match = EXTERNAL_URL_RE.exec(text)) !== null) {
    const start = match.index;
    const cleaned = trimTrailingPunctuation(match[0]);
    if (!cleaned || !/^(?:https?:\/\/|mailto:)/i.test(cleaned)) {
      continue;
    }
    if (start > cursor) {
      segments.push({ kind: "text", value: text.slice(cursor, start) });
    }
    segments.push({ kind: "link", value: cleaned, url: cleaned });
    cursor = start + cleaned.length;
  }

  if (cursor < text.length) {
    segments.push({ kind: "text", value: text.slice(cursor) });
  }
  return segments;
}

export interface RecentPdf {
  path: string;
  fileName: string;
  folder: string;
  pages: number;
  openedAt: number;
}

const RECENTS_KEY = "folio.pdf-reader.recents.v1";
const MAX_RECENTS = 20;

export function loadRecentPdfs(): RecentPdf[] {
  try {
    const raw = localStorage.getItem(RECENTS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(
        (item): item is RecentPdf =>
          Boolean(item) &&
          typeof item === "object" &&
          typeof (item as RecentPdf).path === "string" &&
          (item as RecentPdf).path.length > 0 &&
          typeof (item as RecentPdf).pages === "number",
      )
      .slice(0, MAX_RECENTS)
      .map((item) => {
        const { fileName, folder } = splitPath(item.path);
        return {
          path: item.path,
          fileName: item.fileName || fileName || item.path,
          folder: item.folder ?? folder,
          pages: item.pages,
          openedAt: typeof item.openedAt === "number" ? item.openedAt : 0,
        };
      });
  } catch {
    return [];
  }
}

export function saveRecentPdfs(items: readonly RecentPdf[]): void {
  try {
    // Store only path/metadata — never passwords.
    localStorage.setItem(RECENTS_KEY, JSON.stringify(items.slice(0, MAX_RECENTS)));
  } catch {
    // Ignore storage quota / private-mode failures.
  }
}

export function recordRecentPdf(
  list: readonly RecentPdf[],
  path: string,
  pages: number,
  now = Date.now(),
  max = MAX_RECENTS,
): RecentPdf[] {
  const { fileName, folder } = splitPath(path);
  const entry: RecentPdf = {
    path,
    fileName: fileName || path,
    folder,
    pages,
    openedAt: now,
  };
  const rest = list.filter((item) => item.path !== path);
  return [entry, ...rest].slice(0, max);
}

export function removeRecentPdf(list: readonly RecentPdf[], path: string): RecentPdf[] {
  return list.filter((item) => item.path !== path);
}
