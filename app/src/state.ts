import type {
  AppState,
  ConversionProgressEvent,
  ConvertFileItem,
  FileProgressStatus,
  FileRow,
  QueueFilter,
} from "./types.ts";

export const DEFAULT_FOLDER = "Articles";

export function createInitialState(): AppState {
  return {
    loading: true,
    config: {
      vault: null,
      folder: DEFAULT_FOLDER,
    },
    options: {
      keepAlignment: false,
      noImages: false,
      overwrite: false,
    },
    rows: [],
    isDragging: false,
    notice: null,
  };
}

/** Extract the final path segment for both POSIX and Windows paths. */
export function basename(filePath: string): string {
  const normalized = filePath.replace(/\\/g, "/").replace(/\/+$/, "");
  const idx = normalized.lastIndexOf("/");
  return idx === -1 ? normalized : normalized.slice(idx + 1);
}

/** Return true if a path ends with `.pdf` (case-insensitive). */
export function isPdfPath(filePath: string): boolean {
  return filePath.trim().toLowerCase().endsWith(".pdf");
}

/** Partition dropped/selected paths into valid PDF paths and ignored count. */
export function partitionPdfPaths(paths: string[]): {
  pdfs: string[];
  ignoredCount: number;
} {
  const pdfs: string[] = [];
  let ignoredCount = 0;

  for (const raw of paths) {
    const trimmed = raw.trim();
    if (!trimmed) continue;
    if (isPdfPath(trimmed)) {
      pdfs.push(trimmed);
    } else {
      ignoredCount += 1;
    }
  }

  return { pdfs, ignoredCount };
}

export function isFinishedStatus(status: FileProgressStatus): boolean {
  return (
    status === "written" ||
    status === "skipped" ||
    status === "error" ||
    status === "cancelled"
  );
}

export function isActiveStatus(status: FileProgressStatus): boolean {
  return status === "queued" || status === "converting";
}

/**
 * Append new queued rows for the given PDF paths and return the batch items
 * to send to the Rust backend.
 */
export function enqueueRows(
  rows: FileRow[],
  pdfPaths: string[],
  nextId: () => string,
): { rows: FileRow[]; items: ConvertFileItem[] } {
  const items: ConvertFileItem[] = new Array(pdfPaths.length);
  const added: FileRow[] = new Array(pdfPaths.length);

  for (let i = 0; i < pdfPaths.length; i += 1) {
    const path = pdfPaths[i];
    const id = nextId();
    items[i] = { id, path };
    added[i] = {
      id,
      source: path,
      fileName: basename(path),
      status: "queued",
      skipReason: null,
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: null,
    };
  }

  // Newest submissions appear at the top so the user immediately sees them.
  return {
    rows: rows.length === 0 ? added : [...added, ...rows],
    items,
  };
}

/**
 * Apply a batch of backend progress events in O(rows + events).
 * Later events in the batch overwrite earlier ones for the same row ID,
 * except a late `queued`/`converting` event never regresses a finished row
 * (explicit retries reset the row locally to `queued` first).
 */
export function applyProgressBatch(
  rows: FileRow[],
  events: readonly ConversionProgressEvent[],
): FileRow[] {
  if (events.length === 0) return rows;

  const byId = new Map<string, ConversionProgressEvent>();
  for (let i = 0; i < events.length; i += 1) {
    const event = events[i];
    const prev = byId.get(event.id);
    if (prev && isFinishedStatus(prev.status) && isActiveStatus(event.status)) {
      continue;
    }
    byId.set(event.id, event);
  }

  let changed = false;
  const next = new Array<FileRow>(rows.length);

  for (let i = 0; i < rows.length; i += 1) {
    const row = rows[i];
    const event = byId.get(row.id);
    if (!event) {
      next[i] = row;
      continue;
    }

    byId.delete(row.id);
    if (isFinishedStatus(row.status) && isActiveStatus(event.status)) {
      next[i] = row;
      continue;
    }

    changed = true;
    const source = event.source || row.source;
    const resetting = isActiveStatus(event.status);

    next[i] = {
      ...row,
      source,
      fileName: source === row.source ? row.fileName : basename(source),
      status: event.status,
      skipReason:
        event.skipReason !== undefined
          ? event.skipReason
          : resetting
            ? null
            : (row.skipReason ?? null),
      note: event.note ?? (resetting ? null : row.note),
      title: event.title ?? (resetting ? null : row.title),
      figures:
        event.figures !== null
          ? event.figures
          : resetting
            ? null
            : row.figures,
      warnings: event.warnings,
      error: event.error,
    };
  }

  if (byId.size === 0) {
    return changed ? next : rows;
  }

  const unseen: FileRow[] = [];
  for (const event of byId.values()) {
    unseen.push({
      id: event.id,
      source: event.source,
      fileName: basename(event.source),
      status: event.status,
      skipReason: event.skipReason ?? null,
      note: event.note,
      title: event.title,
      figures: event.figures,
      warnings: event.warnings,
      error: event.error,
    });
  }

  return [...unseen, ...next];
}

/** Apply a single backend progress event to the matching row (or insert if unseen). */
export function applyProgressEvent(
  rows: FileRow[],
  event: ConversionProgressEvent,
): FileRow[] {
  return applyProgressBatch(rows, [event]);
}

/** Reset the given rows back to `queued` before re-submitting them, in O(rows + ids). */
export function resetRowsForRetry(
  rows: FileRow[],
  ids: readonly string[],
): FileRow[] {
  if (ids.length === 0) return rows;
  const target = new Set(ids);
  let changed = false;
  const next = rows.map((row) => {
    if (!target.has(row.id)) return row;
    changed = true;
    return {
      ...row,
      status: "queued" as const,
      skipReason: null,
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: null,
    };
  });
  return changed ? next : rows;
}

/** Reset a single row back to `queued` before re-submitting it. */
export function resetRowForRetry(rows: FileRow[], id: string): FileRow[] {
  return resetRowsForRetry(rows, [id]);
}

/** Remove all finished rows while keeping queued and converting rows. */
export function clearFinishedRows(rows: FileRow[]): FileRow[] {
  return rows.filter((row) => !isFinishedStatus(row.status));
}

export type StatusCounts = Record<FileProgressStatus, number>;

/** Count rows per status in a single O(rows) pass. */
export function countByStatus(rows: readonly FileRow[]): StatusCounts {
  const counts: StatusCounts = {
    queued: 0,
    converting: 0,
    written: 0,
    skipped: 0,
    error: 0,
    cancelled: 0,
  };
  for (let i = 0; i < rows.length; i += 1) {
    counts[rows[i].status] += 1;
  }
  return counts;
}

/** Filter rows by status (`"all"` returns the input array directly). */
export function filterRows(
  rows: readonly FileRow[],
  filter: QueueFilter,
): readonly FileRow[] {
  if (filter === "all") return rows;
  return rows.filter((row) => row.status === filter);
}

/** Collect every errored row as a backend conversion item for bulk retry. */
export function failedRowItems(rows: readonly FileRow[]): ConvertFileItem[] {
  const items: ConvertFileItem[] = [];
  for (let i = 0; i < rows.length; i += 1) {
    const row = rows[i];
    if (row.status === "error") {
      items.push({ id: row.id, path: row.source });
    }
  }
  return items;
}
