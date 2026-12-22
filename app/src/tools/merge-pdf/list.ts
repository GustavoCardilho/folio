import type { MergeRow, PdfProblem, PdfSummary } from "./types";

const naturalBase = new Intl.Collator("pt-BR", {
  numeric: true,
  sensitivity: "base",
});

const naturalExact = new Intl.Collator("pt-BR", {
  numeric: true,
  sensitivity: "variant",
});

/** Natural order ("cap 2" before "cap 10"), with deterministic tie-breaking. */
export function compareNatural(a: string, b: string): number {
  const cmp = naturalBase.compare(a, b);
  return cmp !== 0 ? cmp : naturalExact.compare(a, b);
}

/** Split a POSIX or Windows file path into directory, leaf folder label, file name and separator. */
export function splitPath(filePath: string): {
  dir: string;
  folder: string;
  fileName: string;
  sep: "/" | "\\";
} {
  const sep: "/" | "\\" = filePath.includes("\\") && !filePath.includes("/") ? "\\" : "/";
  const trimmed = filePath.replace(/[\\/]+$/, "");
  const lastSep = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));

  if (lastSep === -1) {
    return { dir: "", folder: "", fileName: trimmed, sep };
  }

  const fileName = trimmed.slice(lastSep + 1);
  const rawDir = trimmed.slice(0, lastSep);

  // Preserve root paths ("/" on POSIX, "C:\" on Windows).
  let dir: string;
  if (rawDir === "") {
    dir = "/";
  } else if (/^[a-zA-Z]:$/.test(rawDir)) {
    dir = `${rawDir}${filePath[lastSep]}`;
  } else {
    dir = rawDir;
  }

  // Leaf folder name for compact row display (full path goes in title).
  const dirClean = rawDir.replace(/[\\/]+$/, "");
  let folder: string;
  if (dirClean === "") {
    folder = "/";
  } else if (/^[a-zA-Z]:$/.test(dirClean)) {
    folder = `${dirClean}${filePath[lastSep]}`;
  } else {
    const parentSep = Math.max(dirClean.lastIndexOf("/"), dirClean.lastIndexOf("\\"));
    folder = parentSep === -1 ? dirClean : dirClean.slice(parentSep + 1);
  }

  return { dir, folder, fileName, sep };
}

/** Suggest "<first file> (mesclado).pdf" inside the first file's folder. */
export function suggestOutputPath(firstPath: string): string {
  const { dir, fileName, sep } = splitPath(firstPath);
  const stem = fileName.replace(/\.pdf$/i, "") || "documento";
  const outputName = `${stem} (mesclado).pdf`;
  if (!dir) return outputName;
  if (dir.endsWith("/") || dir.endsWith("\\")) return `${dir}${outputName}`;
  return `${dir}${sep}${outputName}`;
}

/** Guarantee the output path ends with `.pdf` (case-insensitive). */
export function ensurePdfExtension(filePath: string): string {
  return filePath.toLowerCase().endsWith(".pdf") ? filePath : `${filePath}.pdf`;
}

/**
 * Ask the save dialog until it returns a path that already has `.pdf` (or null).
 * Reopening with the completed name lets Linux GTK's save dialog check overwrite
 * confirmation on the actual `.pdf` target instead of the extensionless input.
 */
export async function resolveSavePdfPath(
  initialPath: string,
  pickPath: (defaultPath: string) => Promise<string | null>,
): Promise<string | null> {
  let defaultPath = initialPath;
  while (true) {
    const selected = await pickPath(defaultPath);
    if (!selected) return null;
    const completed = ensurePdfExtension(selected);
    if (completed === selected) return completed;
    defaultPath = completed;
  }
}

/** Map a viewport pointer Y coordinate to a clamped row index inside the visible scroll box. */
export function indexFromPointerY(
  clientY: number,
  boxTop: number,
  boxBottom: number,
  scrollTop: number,
  rowStride: number,
  count: number,
): number {
  if (count <= 1 || rowStride <= 0) return 0;
  const clampedY = Math.max(boxTop, Math.min(Math.max(boxTop, boxBottom - 1), clientY));
  const contentY = clampedY - boxTop + scrollTop;
  return Math.max(0, Math.min(count - 1, Math.floor(contentY / rowStride)));
}

/** Create new inspecting rows sorted in natural path order and append them to `rows`. */
export function appendSortedPaths(
  rows: readonly MergeRow[],
  paths: readonly string[],
  nextId: () => string,
): { rows: MergeRow[]; added: MergeRow[] } {
  if (paths.length === 0) return { rows: rows as MergeRow[], added: [] };

  const sorted = [...paths].sort(compareNatural);
  const added = new Array<MergeRow>(sorted.length);

  for (let i = 0; i < sorted.length; i += 1) {
    const path = sorted[i];
    const { fileName, folder } = splitPath(path);
    added[i] = {
      id: nextId(),
      path,
      fileName,
      folder,
      inspecting: true,
      pages: null,
      bytes: null,
      problem: null,
    };
  }

  return {
    rows: rows.length === 0 ? added : [...rows, ...added],
    added,
  };
}

export interface InspectUpdate {
  id: string;
  summary: PdfSummary;
}

/**
 * Apply a chunk of `inspect_pdfs` results in O(rows + updates), matched by row id.
 * Removed, cleared or reordered rows are handled safely.
 */
export function applyInspectResults(
  rows: readonly MergeRow[],
  updates: readonly InspectUpdate[],
): MergeRow[] {
  if (rows.length === 0 || updates.length === 0) return rows as MergeRow[];

  const byId = new Map<string, PdfSummary>();
  for (let i = 0; i < updates.length; i += 1) {
    byId.set(updates[i].id, updates[i].summary);
  }

  let changed = false;
  const next = new Array<MergeRow>(rows.length);

  for (let i = 0; i < rows.length; i += 1) {
    const row = rows[i];
    const summary = byId.get(row.id);
    if (!summary) {
      next[i] = row;
      continue;
    }

    changed = true;
    next[i] = {
      ...row,
      inspecting: false,
      pages: summary.pages,
      bytes: summary.bytes,
      problem: summary.problem,
    };
  }

  return changed ? next : (rows as MergeRow[]);
}

/** Mark rows matching `path` with a problem discovered during merge, in O(rows). */
export function markPathProblem(
  rows: readonly MergeRow[],
  path: string,
  problem: PdfProblem,
): MergeRow[] {
  let changed = false;
  const next = new Array<MergeRow>(rows.length);

  for (let i = 0; i < rows.length; i += 1) {
    const row = rows[i];
    if (row.path === path && (row.problem !== problem || row.inspecting)) {
      changed = true;
      next[i] = { ...row, inspecting: false, problem };
    } else {
      next[i] = row;
    }
  }

  return changed ? next : (rows as MergeRow[]);
}

/** Move a row from `fromIndex` to `toIndex` in O(rows). */
export function moveRow(
  rows: readonly MergeRow[],
  fromIndex: number,
  toIndex: number,
): MergeRow[] {
  if (
    fromIndex === toIndex ||
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= rows.length ||
    toIndex >= rows.length
  ) {
    return rows as MergeRow[];
  }

  const next = rows.slice();
  const [item] = next.splice(fromIndex, 1);
  next.splice(toIndex, 0, item);
  return next;
}

/** Remove one row by id in O(rows). */
export function removeRow(rows: readonly MergeRow[], id: string): MergeRow[] {
  const index = rows.findIndex((row) => row.id === id);
  if (index === -1) return rows as MergeRow[];
  const next = rows.slice();
  next.splice(index, 1);
  return next;
}

/** Remove every row whose id is in `ids` in O(rows). */
export function removeRowsByIds(
  rows: readonly MergeRow[],
  ids: ReadonlySet<string>,
): MergeRow[] {
  if (ids.size === 0 || rows.length === 0) return rows as MergeRow[];
  let removed = false;
  const next: MergeRow[] = [];
  for (let i = 0; i < rows.length; i += 1) {
    if (ids.has(rows[i].id)) {
      removed = true;
    } else {
      next.push(rows[i]);
    }
  }
  return removed ? next : (rows as MergeRow[]);
}

/** Remove every row currently flagged with a problem in O(rows). */
export function removeProblemRows(rows: readonly MergeRow[]): MergeRow[] {
  let hasProblem = false;
  for (let i = 0; i < rows.length; i += 1) {
    if (rows[i].problem !== null) {
      hasProblem = true;
      break;
    }
  }
  if (!hasProblem) return rows as MergeRow[];
  return rows.filter((row) => row.problem === null);
}

/** Sort rows by file name in natural order, breaking ties by full path. */
export function sortRowsByName(rows: readonly MergeRow[]): MergeRow[] {
  if (rows.length < 2) return rows as MergeRow[];
  return [...rows].sort((a, b) => {
    const byName = compareNatural(a.fileName, b.fileName);
    return byName !== 0 ? byName : compareNatural(a.path, b.path);
  });
}

/** Reverse row order in O(rows). */
export function reverseRows(rows: readonly MergeRow[]): MergeRow[] {
  if (rows.length < 2) return rows as MergeRow[];
  const next = rows.slice();
  next.reverse();
  return next;
}

/** Split an array into sequential chunks of at most `size` items. */
export function chunkArray<T>(items: readonly T[], size: number): T[][] {
  if (items.length === 0) return [];
  const chunkSize = Math.max(1, size);
  const chunks: T[][] = [];
  for (let i = 0; i < items.length; i += chunkSize) {
    chunks.push(items.slice(i, i + chunkSize));
  }
  return chunks;
}

export type MergeBlockReason = "empty" | "need_two" | "expanding" | "inspecting" | "problems";

export interface ListStats {
  total: number;
  inspecting: number;
  problems: number;
  pages: number;
  bytes: number;
  canMerge: boolean;
  blockReason: MergeBlockReason | null;
}

/** Compute list totals and merge readiness in a single O(rows) pass. */
export function summarizeList(rows: readonly MergeRow[], isExpanding = false): ListStats {
  let inspecting = 0;
  let problems = 0;
  let pages = 0;
  let bytes = 0;

  for (let i = 0; i < rows.length; i += 1) {
    const row = rows[i];
    if (row.inspecting) inspecting += 1;
    if (row.problem !== null) problems += 1;
    if (row.pages !== null) pages += row.pages;
    if (row.bytes !== null) bytes += row.bytes;
  }

  const total = rows.length;
  let blockReason: MergeBlockReason | null = null;
  if (total === 0) {
    blockReason = "empty";
  } else if (problems > 0) {
    blockReason = "problems";
  } else if (isExpanding) {
    blockReason = "expanding";
  } else if (inspecting > 0) {
    blockReason = "inspecting";
  } else if (total < 2) {
    blockReason = "need_two";
  }

  return {
    total,
    inspecting,
    problems,
    pages,
    bytes,
    canMerge: blockReason === null,
    blockReason,
  };
}
