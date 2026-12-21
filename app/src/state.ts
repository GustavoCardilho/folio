import type {
  AppState,
  ConversionProgressEvent,
  ConvertFileItem,
  FileProgressStatus,
  FileRow,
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
  return status === "written" || status === "skipped" || status === "error";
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
  const items: ConvertFileItem[] = [];
  const added: FileRow[] = [];

  for (const path of pdfPaths) {
    const id = nextId();
    items.push({ id, path });
    added.push({
      id,
      source: path,
      fileName: basename(path),
      status: "queued",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: null,
    });
  }

  // Newest submissions appear at the top so the user immediately sees them.
  return {
    rows: [...added, ...rows],
    items,
  };
}

/** Apply a backend progress event to the matching row (or insert if unseen). */
export function applyProgressEvent(
  rows: FileRow[],
  event: ConversionProgressEvent,
): FileRow[] {
  let matched = false;
  const updated = rows.map((row) => {
    if (row.id !== event.id) return row;
    matched = true;
    return {
      ...row,
      source: event.source || row.source,
      fileName: basename(event.source || row.source),
      status: event.status,
      note: event.note ?? (event.status === "queued" || event.status === "converting" ? null : row.note),
      title: event.title ?? (event.status === "queued" || event.status === "converting" ? null : row.title),
      figures:
        event.figures !== null
          ? event.figures
          : event.status === "queued" || event.status === "converting"
            ? null
            : row.figures,
      warnings: event.warnings,
      error: event.error,
    };
  });

  if (matched) return updated;

  return [
    {
      id: event.id,
      source: event.source,
      fileName: basename(event.source),
      status: event.status,
      note: event.note,
      title: event.title,
      figures: event.figures,
      warnings: event.warnings,
      error: event.error,
    },
    ...rows,
  ];
}

/** Reset an errored row back to `queued` before re-submitting it. */
export function resetRowForRetry(rows: FileRow[], id: string): FileRow[] {
  return rows.map((row) => {
    if (row.id !== id) return row;
    return {
      ...row,
      status: "queued",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: null,
    };
  });
}

/** Remove all finished rows while keeping queued and converting rows. */
export function clearFinishedRows(rows: FileRow[]): FileRow[] {
  return rows.filter((row) => !isFinishedStatus(row.status));
}
