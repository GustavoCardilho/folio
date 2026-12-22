import { describe, expect, test } from "bun:test";

import type { BatchOutcome } from "./batch";
import { buildBatchSummary } from "./batch-summary";

function outcome(partial: Partial<BatchOutcome>): BatchOutcome {
  return {
    written: 0,
    skipped: 0,
    errors: 0,
    cancelled: 0,
    notes: [],
    firstError: null,
    ...partial,
  };
}

describe("buildBatchSummary", () => {
  test("returns null for empty or fully cancelled batches", () => {
    expect(buildBatchSummary(outcome({}), "/vault/Articles")).toBeNull();
    expect(buildBatchSummary(outcome({ cancelled: 3 }), "/vault/Articles")).toBeNull();
  });

  test("returns green success when all files converted cleanly", () => {
    const summary = buildBatchSummary(
      outcome({ written: 3, notes: ["/vault/Articles/a.md", "/vault/Articles/b.md"] }),
      "/vault/Articles",
    );
    expect(summary).not.toBeNull();
    expect(summary!.tone).toBe("success");
    expect(summary!.title).toBe("Pronto! 3 PDFs viraram notas");
    expect(summary!.primaryKind).toBe("read");
    expect(summary!.canRetry).toBe(false);
    expect(summary!.firstNote).toBe("/vault/Articles/a.md");
    expect(summary!.facts.map((f) => f.value)).toEqual(["3 notas", "/vault/Articles"]);
  });

  test("returns non-green error card when nothing worked and offers retry", () => {
    const summary = buildBatchSummary(
      outcome({ errors: 2, firstError: "PDF corrupted" }),
      "/vault/Articles",
    );
    expect(summary).not.toBeNull();
    expect(summary!.tone).toBe("error");
    expect(summary!.primaryKind).toBe("retry");
    expect(summary!.canRetry).toBe(true);
    expect(summary!.description).toBe("PDF corrupted");
  });

  test("returns partial warning card when a batch has both written notes and failures", () => {
    const summary = buildBatchSummary(
      outcome({ written: 2, errors: 1, notes: ["/vault/Articles/a.md"], firstError: "boom" }),
      "/vault/Articles",
    );
    expect(summary).not.toBeNull();
    expect(summary!.tone).toBe("partial");
    expect(summary!.title).toBe("Terminei, mas 1 PDF deu erro");
    expect(summary!.primaryKind).toBe("retry");
    expect(summary!.canRetry).toBe(true);
    expect(summary!.firstNote).toBe("/vault/Articles/a.md");
  });

  test("is never green when everything was skipped and nothing new was written", () => {
    const summary = buildBatchSummary(
      outcome({
        skipped: 2,
        skipReasons: { already_exists: 2, duplicate_in_batch: 0, ambiguous_note: 0 },
        notes: ["/vault/Articles/a.md"],
      }),
      "/vault/Articles",
    );
    expect(summary).not.toBeNull();
    expect(summary!.tone).toBe("partial");
    expect(summary!.primaryKind).toBe("read");
  });
});
