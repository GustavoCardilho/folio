import { isFinishedStatus } from "@/state";
import type { FileRow } from "@/types";

/** How a batch of conversions ended, once none of its rows is still running. */
export interface BatchOutcome {
  written: number;
  skipped: number;
  errors: number;
  /** Notes Folio wrote or found already there, in queue order. */
  notes: string[];
  /** The first error message, to show as detail. */
  firstError: string | null;
}

/**
 * Settle a batch: `null` while any of its rows is queued or converting.
 * Rows the user already cleared from the queue are simply left out.
 */
export function settleBatch(rows: FileRow[], ids: readonly string[]): BatchOutcome | null {
  const wanted = new Set(ids);
  const members = rows.filter((row) => wanted.has(row.id));
  if (members.some((row) => !isFinishedStatus(row.status))) return null;

  const outcome: BatchOutcome = { written: 0, skipped: 0, errors: 0, notes: [], firstError: null };
  for (const row of members) {
    if (row.status === "written") outcome.written += 1;
    else if (row.status === "skipped") outcome.skipped += 1;
    else if (row.status === "error") {
      outcome.errors += 1;
      outcome.firstError ??= row.error;
    }
    if (row.note && (row.status === "written" || row.status === "skipped")) {
      outcome.notes.push(row.note);
    }
  }
  return outcome;
}

/** Share of the given rows that already finished, 0..100 (100 for none). */
export function finishedPercent(rows: FileRow[]): number {
  if (rows.length === 0) return 100;
  const done = rows.filter((row) => isFinishedStatus(row.status)).length;
  return Math.round((done / rows.length) * 100);
}
