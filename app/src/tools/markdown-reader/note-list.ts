import { fold } from "./text";
import type { NoteSummary } from "./types";

export interface IndexedNote {
  note: NoteSummary;
  /** Everything the filter looks at, folded once. */
  haystack: string;
}

export function indexNotes(notes: NoteSummary[]): IndexedNote[] {
  return notes.map((note) => ({
    note,
    haystack: fold([note.title, note.fileName, note.folder, note.year ?? "", ...note.authors].join("\n")),
  }));
}

/** Notes that contain every word of the query, in the same order. */
export function filterNotes(index: IndexedNote[], query: string): NoteSummary[] {
  const words = fold(query).split(/\s+/).filter(Boolean);
  return index.filter(({ haystack }) => words.every((word) => haystack.includes(word))).map(({ note }) => note);
}

/** Rows to draw for a list of fixed-height rows; `end` is exclusive. */
export function visibleRange(
  scrollTop: number,
  viewport: number,
  rowHeight: number,
  count: number,
  overscan = 8,
): { start: number; end: number } {
  const first = Math.floor(Math.max(0, scrollTop) / rowHeight);
  const start = Math.min(Math.max(0, first - overscan), Math.max(0, count - 1));
  const end = Math.min(count, first + Math.ceil(viewport / rowHeight) + 1 + overscan);
  return { start, end: Math.max(start, end) };
}

/** Where a navigation key moves the active row, or `null` for other keys. */
export function moveActive(key: string, active: number, count: number, page: number): number | null {
  const steps: Record<string, number> = {
    ArrowDown: active + 1,
    ArrowUp: active - 1,
    PageDown: active + page,
    PageUp: active - page,
    Home: 0,
    End: count - 1,
  };
  if (count === 0 || !(key in steps)) return null;
  return Math.min(count - 1, Math.max(0, steps[key]));
}

const DAY = 24 * 60 * 60 * 1000;

/** "hoje", "ontem", "12 de mar." or "12 de mar. de 2024". */
export function formatDate(ms: number, now: number): string {
  const startOfDay = (time: number) => new Date(time).setHours(0, 0, 0, 0);
  const days = Math.round((startOfDay(now) - startOfDay(ms)) / DAY);
  if (days === 0) return "hoje";
  if (days === 1) return "ontem";
  const sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
  return new Date(ms).toLocaleDateString("pt-BR", {
    day: "numeric",
    month: "short",
    ...(sameYear ? {} : { year: "numeric" }),
  });
}

/** "Ana, Beto e mais 3" */
export function formatAuthors(authors: string[]): string {
  if (authors.length <= 2) return authors.join(", ");
  return `${authors.slice(0, 2).join(", ")} e mais ${authors.length - 2}`;
}
