import { describe, expect, test } from "bun:test";

import type { ConversionProgressEvent, FileRow } from "@/types";
import {
  createBatchTracker,
  finishedPercent,
  recordBatchEvents,
  trackBatch,
  untrackBatch,
} from "./batch";
import { batchMessage } from "./copy";

function row(id: string, status: FileRow["status"], extra: Partial<FileRow> = {}): FileRow {
  return {
    id,
    source: `/pdfs/${id}.pdf`,
    fileName: `${id}.pdf`,
    status,
    note: null,
    title: null,
    figures: null,
    warnings: [],
    error: null,
    ...extra,
  };
}

function event(
  id: string,
  status: ConversionProgressEvent["status"],
  extra: Partial<ConversionProgressEvent> = {},
): ConversionProgressEvent {
  return {
    id,
    source: `/pdfs/${id}.pdf`,
    status,
    note: null,
    title: null,
    figures: null,
    warnings: [],
    error: null,
    ...extra,
  };
}

describe("BatchTracker", () => {
  test("stays pending while any job is still running", () => {
    const tracker = createBatchTracker();
    trackBatch(tracker, ["a", "b"]);

    const settled = recordBatchEvents(tracker, [
      event("a", "written", { note: "/v/A/a.md" }),
      event("b", "converting"),
    ]);
    expect(settled).toEqual([]);
  });

  test("preserves exact final counts even if visible rows were cleared mid-batch", () => {
    const tracker = createBatchTracker();
    trackBatch(tracker, ["a", "b", "c", "d", "e"]);

    // First half completes (imagine user clicks "Limpar concluídos" now).
    expect(
      recordBatchEvents(tracker, [
        event("a", "written", { note: "/v/A/a.md" }),
        event("b", "skipped", { note: "/v/A/b.md" }),
        event("c", "error", { error: "boom" }),
      ]),
    ).toEqual([]);

    // Second half finishes with another error and a cancellation.
    const settled = recordBatchEvents(tracker, [
      event("d", "error", { error: "second" }),
      event("e", "cancelled"),
    ]);

    expect(settled).toEqual([
      {
        written: 1,
        skipped: 1,
        errors: 2,
        cancelled: 1,
        notes: ["/v/A/a.md", "/v/A/b.md"],
        firstError: "boom",
      },
    ]);
  });

  test("ignores duplicate terminal events and supports retry of a failed job mid-batch", () => {
    const tracker = createBatchTracker();
    trackBatch(tracker, ["a", "b"]);

    // "a" fails; "b" is still running.
    expect(recordBatchEvents(tracker, [event("a", "error", { error: "first" })])).toEqual([]);
    // User retries "a" as a new batch while batch 1 is still running.
    trackBatch(tracker, ["a"]);

    // Retry succeeds -> batch 2 settles; batch 1 still waits on "b".
    expect(
      recordBatchEvents(tracker, [event("a", "written", { note: "/v/A/a.md" })]),
    ).toEqual([
      {
        written: 1,
        skipped: 0,
        errors: 0,
        cancelled: 0,
        notes: ["/v/A/a.md"],
        firstError: null,
      },
    ]);

    // Now "b" finishes -> batch 1 settles with its original error + written count.
    expect(
      recordBatchEvents(tracker, [event("b", "written", { note: "/v/A/b.md" })]),
    ).toEqual([
      {
        written: 1,
        skipped: 0,
        errors: 1,
        cancelled: 0,
        notes: ["/v/A/b.md"],
        firstError: "first",
      },
    ]);
  });

  test("untrackBatch removes a batch that failed to start", () => {
    const tracker = createBatchTracker();
    const id = trackBatch(tracker, ["a", "b"]);
    untrackBatch(tracker, id);
    expect(tracker.batches.size).toBe(0);
    expect(tracker.jobToBatch.size).toBe(0);
  });
});

describe("finishedPercent", () => {
  test("is 100 for no rows", () => {
    expect(finishedPercent([])).toBe(100);
  });

  test("rounds the finished share including cancelled rows", () => {
    const rows = [
      row("a", "written"),
      row("b", "cancelled"),
      row("c", "converting"),
      row("d", "queued"),
    ];
    expect(finishedPercent(rows)).toBe(50);
  });
});

describe("batchMessage", () => {
  const outcome = (written: number, skipped: number, errors: number, cancelled = 0) => ({
    written,
    skipped,
    errors,
    cancelled,
    notes: [],
    firstError: null,
  });

  test("celebrates a clean batch", () => {
    expect(batchMessage(outcome(3, 0, 0))).toEqual({
      tone: "celebrate",
      text: "Pronto! 3 PDFs viraram notas ✨",
    });
    expect(batchMessage(outcome(1, 0, 0)).text).toBe("Pronto! Seu PDF virou nota ✨");
  });

  test("reports a failed batch as an error", () => {
    expect(batchMessage(outcome(0, 0, 2)).tone).toBe("error");
  });

  test("reports a fully cancelled batch as info", () => {
    expect(batchMessage(outcome(0, 0, 0, 1))).toEqual({
      tone: "info",
      text: "Cancelado! Tirei esse PDF da fila.",
    });
    expect(batchMessage(outcome(0, 0, 0, 4))).toEqual({
      tone: "info",
      text: "Cancelado! Tirei 4 PDFs da fila.",
    });
  });

  test("explains a batch where every note already existed", () => {
    expect(batchMessage(outcome(0, 2, 0)).tone).toBe("info");
  });

  test("lists a mixed batch including cancelled and warns when something failed", () => {
    expect(batchMessage(outcome(2, 1, 1, 3))).toEqual({
      tone: "warning",
      text: "Terminei! 2 viraram notas, 1 já existia, 1 deu erro e 3 cancelados. Dá uma olhada na fila.",
    });
    expect(batchMessage(outcome(1, 0, 0, 2))).toEqual({
      tone: "success",
      text: "Terminei! 1 virou nota e 2 cancelados.",
    });
  });
});
