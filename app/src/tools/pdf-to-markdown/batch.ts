import { isFinishedStatus } from "@/state";
import type { ConversionProgressEvent, FileRow, SkipReason } from "@/types";

export type SkipReasonCounts = Record<SkipReason, number>;

/** How a batch of conversions ended, once none of its jobs is still running. */
export interface BatchOutcome {
  written: number;
  skipped: number;
  skipReasons?: Partial<SkipReasonCounts>;
  errors: number;
  cancelled: number;
  /** Notes Folio wrote or found already there. */
  notes: string[];
  /** The first error message, to show as detail. */
  firstError: string | null;
}

export interface TrackedBatch {
  id: number;
  pending: Set<string>;
  written: number;
  skipped: number;
  skipReasons: SkipReasonCounts;
  errors: number;
  cancelled: number;
  notes: string[];
  firstError: string | null;
}

/**
 * Tracks submitted batches by job ID independently of the visible queue rows,
 * so clearing finished rows mid-run never loses a batch's final counts.
 */
export interface BatchTracker {
  nextBatchId: number;
  batches: Map<number, TrackedBatch>;
  jobToBatch: Map<string, number>;
}

export function createBatchTracker(): BatchTracker {
  return {
    nextBatchId: 1,
    batches: new Map(),
    jobToBatch: new Map(),
  };
}

/** Register a new batch of job IDs and return its tracking ID. */
export function trackBatch(
  tracker: BatchTracker,
  jobIds: readonly string[],
): number {
  const id = tracker.nextBatchId;
  tracker.nextBatchId += 1;

  const pending = new Set<string>();
  for (let i = 0; i < jobIds.length; i += 1) {
    const jobId = jobIds[i];
    pending.add(jobId);
    tracker.jobToBatch.set(jobId, id);
  }

  tracker.batches.set(id, {
    id,
    pending,
    written: 0,
    skipped: 0,
    skipReasons: {
      already_exists: 0,
      duplicate_in_batch: 0,
      ambiguous_note: 0,
    },
    errors: 0,
    cancelled: 0,
    notes: [],
    firstError: null,
  });

  return id;
}

/** Remove an active batch (e.g. when the backend call failed before starting). */
export function untrackBatch(tracker: BatchTracker, batchId: number): void {
  const batch = tracker.batches.get(batchId);
  if (!batch) return;
  for (const jobId of batch.pending) {
    if (tracker.jobToBatch.get(jobId) === batchId) {
      tracker.jobToBatch.delete(jobId);
    }
  }
  tracker.batches.delete(batchId);
}

/**
 * Apply a batch of progress events in O(events) and return every batch that
 * reached completion with this update.
 */
export function recordBatchEvents(
  tracker: BatchTracker,
  events: readonly ConversionProgressEvent[],
): BatchOutcome[] {
  const settled: BatchOutcome[] = [];

  for (let i = 0; i < events.length; i += 1) {
    const event = events[i];
    if (!isFinishedStatus(event.status)) continue;

    const batchId = tracker.jobToBatch.get(event.id);
    if (batchId === undefined) continue;

    tracker.jobToBatch.delete(event.id);
    const batch = tracker.batches.get(batchId);
    if (!batch || !batch.pending.delete(event.id)) continue;

    if (event.status === "written") {
      batch.written += 1;
    } else if (event.status === "skipped") {
      batch.skipped += 1;
      const reason: SkipReason = event.skipReason ?? "already_exists";
      batch.skipReasons[reason] += 1;
    } else if (event.status === "error") {
      batch.errors += 1;
      batch.firstError ??= event.error;
    } else if (event.status === "cancelled") {
      batch.cancelled += 1;
    }

    if (event.note && (event.status === "written" || event.status === "skipped")) {
      batch.notes.push(event.note);
    }

    if (batch.pending.size === 0) {
      tracker.batches.delete(batchId);
      settled.push({
        written: batch.written,
        skipped: batch.skipped,
        skipReasons: { ...batch.skipReasons },
        errors: batch.errors,
        cancelled: batch.cancelled,
        notes: batch.notes,
        firstError: batch.firstError,
      });
    }
  }

  return settled;
}

/** Share of the given rows that already finished, 0..100 (100 for none). */
export function finishedPercent(rows: readonly FileRow[]): number {
  if (rows.length === 0) return 100;
  let done = 0;
  for (let i = 0; i < rows.length; i += 1) {
    if (isFinishedStatus(rows[i].status)) done += 1;
  }
  return Math.round((done / rows.length) * 100);
}
