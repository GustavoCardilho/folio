import type { ThumbnailBadge, ThumbnailBadgeTone } from "@/tools/pdf-tool/PdfThumbnailGrid";
import type { PlannedPart } from "@/tools/pdf-tool/types";

const PART_TONES: readonly ThumbnailBadgeTone[] = [
  "part-1",
  "part-2",
  "part-3",
  "part-4",
  "part-5",
];

/**
 * Parse valid 1-based page numbers out of a range expression like `"1-3, 5, 8-"`.
 * Returns `null` if any non-empty part cannot be parsed cleanly.
 */
export function parseSelectedPages(text: string, totalPages: number): Set<number> | null {
  const result = new Set<number>();
  const trimmed = text.trim();
  if (!trimmed) return result;
  if (totalPages <= 0) return null;

  for (const raw of trimmed.split(",")) {
    const part = raw.trim();
    if (!part) return null;
    if (part.includes("-")) {
      const pieces = part.split("-");
      if (pieces.length !== 2) return null;
      const left = pieces[0].trim();
      const right = pieces[1].trim();
      if (!/^\d+$/.test(left)) return null;
      const start = Number.parseInt(left, 10);
      if (start < 1 || start > totalPages) return null;
      let end = totalPages;
      if (right !== "") {
        if (!/^\d+$/.test(right)) return null;
        end = Number.parseInt(right, 10);
        if (end < 1 || end > totalPages || start > end) return null;
      }
      for (let p = start; p <= end; p += 1) {
        result.add(p);
      }
    } else {
      if (!/^\d+$/.test(part)) return null;
      const page = Number.parseInt(part, 10);
      if (page < 1 || page > totalPages) return null;
      result.add(page);
    }
  }
  return result;
}

/** Format a set of 1-based page numbers into compact sorted ranges (e.g. `"1-3, 5, 8-10"`). */
export function formatPagesAsRanges(pages: Iterable<number>): string {
  const sorted = Array.from(new Set(pages))
    .filter((p) => Number.isInteger(p) && p >= 1)
    .sort((a, b) => a - b);
  if (sorted.length === 0) return "";

  const parts: string[] = [];
  let start = sorted[0];
  let end = sorted[0];
  for (let i = 1; i < sorted.length; i += 1) {
    const page = sorted[i];
    if (page === end + 1) {
      end = page;
    } else {
      parts.push(start === end ? String(start) : `${start}-${end}`);
      start = page;
      end = page;
    }
  }
  parts.push(start === end ? String(start) : `${start}-${end}`);
  return parts.join(", ");
}

/** Toggle one page in a range string when the user clicks a thumbnail. */
export function togglePageInRangeText(
  currentText: string,
  page: number,
  totalPages: number,
): string {
  const parsed = parseSelectedPages(currentText, totalPages);
  if (parsed === null) {
    const trimmed = currentText.trim().replace(/,\s*$/, "");
    return trimmed ? `${trimmed}, ${page}` : String(page);
  }
  if (parsed.has(page)) parsed.delete(page);
  else parsed.add(page);
  return formatPagesAsRanges(parsed);
}

/** Add an inclusive span of pages (Shift+click on thumbnails) into a range string. */
export function addSpanToRangeText(
  currentText: string,
  fromPage: number,
  toPage: number,
  totalPages: number,
): string {
  const lo = Math.max(1, Math.min(fromPage, toPage));
  const hi = Math.min(totalPages, Math.max(fromPage, toPage));
  const parsed = parseSelectedPages(currentText, totalPages) ?? new Set<number>();
  for (let p = lo; p <= hi; p += 1) {
    parsed.add(p);
  }
  return formatPagesAsRanges(parsed);
}

/** Build thumbnail selection highlights and per-part badges from a live `planSplitPdf` preview. */
export function buildThumbnailHighlights(
  parts: readonly PlannedPart[],
  mode: "ranges" | "every" | "eachPage" | "extract",
): { selected: Set<number>; badges: Map<number, ThumbnailBadge> } {
  const selected = new Set<number>();
  const badges = new Map<number, ThumbnailBadge>();

  for (let idx = 0; idx < parts.length; idx += 1) {
    const part = parts[idx];
    const badge: ThumbnailBadge =
      mode === "extract"
        ? { label: "Extrair", tone: "part-1" }
        : { label: `Parte ${idx + 1}`, tone: PART_TONES[idx % PART_TONES.length] };

    for (let r = 0; r < part.ranges.length; r += 1) {
      const range = part.ranges[r];
      for (let p = range.start; p <= range.end; p += 1) {
        selected.add(p);
        if (!badges.has(p)) {
          badges.set(p, badge);
        }
      }
    }
  }

  return { selected, badges };
}
