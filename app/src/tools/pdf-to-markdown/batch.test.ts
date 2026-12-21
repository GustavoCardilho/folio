import { describe, expect, test } from "bun:test";

import type { FileRow } from "@/types";
import { finishedPercent, settleBatch } from "./batch";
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

describe("settleBatch", () => {
  test("is null while a row is still running", () => {
    const rows = [row("a", "written"), row("b", "converting")];
    expect(settleBatch(rows, ["a", "b"])).toBeNull();
  });

  test("counts outcomes and collects notes and the first error", () => {
    const rows = [
      row("a", "written", { note: "/v/A/a.md" }),
      row("b", "skipped", { note: "/v/A/b.md" }),
      row("c", "error", { error: "boom" }),
      row("d", "error", { error: "second" }),
      row("other", "queued"),
    ];
    expect(settleBatch(rows, ["a", "b", "c", "d"])).toEqual({
      written: 1,
      skipped: 1,
      errors: 2,
      notes: ["/v/A/a.md", "/v/A/b.md"],
      firstError: "boom",
    });
  });

  test("ignores rows that were cleared from the queue", () => {
    const rows = [row("a", "written")];
    expect(settleBatch(rows, ["a", "gone"])?.written).toBe(1);
  });
});

describe("finishedPercent", () => {
  test("is 100 for no rows", () => {
    expect(finishedPercent([])).toBe(100);
  });

  test("rounds the finished share", () => {
    const rows = [row("a", "written"), row("b", "converting"), row("c", "queued")];
    expect(finishedPercent(rows)).toBe(33);
  });
});

describe("batchMessage", () => {
  const outcome = (written: number, skipped: number, errors: number) => ({
    written,
    skipped,
    errors,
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

  test("explains a batch where every note already existed", () => {
    expect(batchMessage(outcome(0, 2, 0)).tone).toBe("info");
  });

  test("lists a mixed batch and warns when something failed", () => {
    expect(batchMessage(outcome(2, 1, 1))).toEqual({
      tone: "warning",
      text: "Terminei! 2 viraram notas, 1 já existia e 1 deu erro. Dá uma olhada na fila.",
    });
    expect(batchMessage(outcome(1, 1, 0)).tone).toBe("success");
  });
});
