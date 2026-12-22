import { describe, expect, test } from "bun:test";
import { strings } from "./i18n.ts";
import {
  applyProgressBatch,
  applyProgressEvent,
  basename,
  clearFinishedRows,
  countByStatus,
  createInitialState,
  DEFAULT_FOLDER,
  enqueueRows,
  failedRowItems,
  filterRows,
  isActiveStatus,
  isFinishedStatus,
  isPdfPath,
  partitionPdfPaths,
  resetRowForRetry,
  resetRowsForRetry,
} from "./state.ts";
import type { ConversionProgressEvent } from "./types.ts";

describe("path helpers", () => {
  test("extracts basename across POSIX and Windows paths", () => {
    expect(basename("/home/user/papers/artigo.pdf")).toBe("artigo.pdf");
    expect(basename("C:\\Users\\gustavo\\Docs\\paper.PDF")).toBe("paper.PDF");
    expect(basename("standalone.pdf")).toBe("standalone.pdf");
  });

  test("filters PDF paths case-insensitively and counts ignored files", () => {
    expect(isPdfPath("/tmp/a.pdf")).toBe(true);
    expect(isPdfPath("/tmp/A.PDF")).toBe(true);
    expect(isPdfPath("/tmp/notes.md")).toBe(false);

    const result = partitionPdfPaths([
      "/tmp/one.pdf",
      "/tmp/readme.txt",
      "/tmp/TWO.PDF",
      "/tmp/image.png",
    ]);
    expect(result.pdfs).toEqual(["/tmp/one.pdf", "/tmp/TWO.PDF"]);
    expect(result.ignoredCount).toBe(2);
  });
});

describe("queue state transitions", () => {
  test("creates initial state with Articles default folder", () => {
    const state = createInitialState();
    expect(state.config.vault).toBeNull();
    expect(state.config.folder).toBe(DEFAULT_FOLDER);
    expect(state.options).toEqual({
      keepAlignment: false,
      noImages: false,
      overwrite: false,
    });
  });

  test("classifies cancelled as finished and not active", () => {
    expect(isFinishedStatus("cancelled")).toBe(true);
    expect(isActiveStatus("cancelled")).toBe(false);
    expect(isFinishedStatus("queued")).toBe(false);
    expect(isActiveStatus("queued")).toBe(true);
    expect(isActiveStatus("converting")).toBe(true);
  });

  test("enqueues rows, applies progress events, retries errors, and clears finished", () => {
    let seq = 0;
    const nextId = () => `id-${++seq}`;

    const { rows: queued, items } = enqueueRows(
      [],
      ["/papers/a.pdf", "/papers/b.pdf", "/papers/c.pdf"],
      nextId,
    );
    expect(items).toEqual([
      { id: "id-1", path: "/papers/a.pdf" },
      { id: "id-2", path: "/papers/b.pdf" },
      { id: "id-3", path: "/papers/c.pdf" },
    ]);
    expect(queued.map((r) => [r.id, r.status])).toEqual([
      ["id-1", "queued"],
      ["id-2", "queued"],
      ["id-3", "queued"],
    ]);

    const converting = applyProgressEvent(queued, {
      id: "id-1",
      source: "/papers/a.pdf",
      status: "converting",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: null,
    });
    expect(converting.find((r) => r.id === "id-1")?.status).toBe("converting");

    const updated = applyProgressBatch(converting, [
      {
        id: "id-1",
        source: "/papers/a.pdf",
        status: "written",
        note: "/vault/Articles/Estudo.md",
        title: "Estudo sobre Redes",
        figures: 3,
        warnings: ["caption missing for fig-2"],
        error: null,
      },
      {
        id: "id-2",
        source: "/papers/b.pdf",
        status: "error",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: "convert is not wired yet",
      },
      {
        id: "id-3",
        source: "/papers/c.pdf",
        status: "cancelled",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
    ]);

    const row1 = updated.find((r) => r.id === "id-1")!;
    expect(row1.status).toBe("written");
    expect(row1.title).toBe("Estudo sobre Redes");
    expect(row1.figures).toBe(3);
    expect(row1.warnings).toEqual(["caption missing for fig-2"]);
    expect(row1.note).toBe("/vault/Articles/Estudo.md");
    expect(updated.find((r) => r.id === "id-2")?.error).toBe(
      "convert is not wired yet",
    );
    expect(updated.find((r) => r.id === "id-3")?.status).toBe("cancelled");

    expect(countByStatus(updated)).toEqual({
      queued: 0,
      converting: 0,
      written: 1,
      skipped: 0,
      error: 1,
      cancelled: 1,
    });
    expect(filterRows(updated, "error").map((r) => r.id)).toEqual(["id-2"]);
    expect(failedRowItems(updated)).toEqual([
      { id: "id-2", path: "/papers/b.pdf" },
    ]);

    const retried = resetRowForRetry(updated, "id-2");
    expect(retried.find((r) => r.id === "id-2")?.status).toBe("queued");
    expect(retried.find((r) => r.id === "id-2")?.error).toBeNull();

    // Clearing finished removes id-1 (written) and id-3 (cancelled), keeps id-2 (queued)
    const remaining = clearFinishedRows(retried);
    expect(remaining.map((r) => r.id)).toEqual(["id-2"]);
  });

  test("applies multiple events for the same id in order within one batch", () => {
    const { rows } = enqueueRows([], ["/papers/a.pdf"], () => "id-1");
    const next = applyProgressBatch(rows, [
      {
        id: "id-1",
        source: "/papers/a.pdf",
        status: "converting",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
      {
        id: "id-1",
        source: "/papers/a.pdf",
        status: "written",
        note: "/vault/Articles/a.md",
        title: "Paper A",
        figures: 1,
        warnings: [],
        error: null,
      },
    ]);
    expect(next[0].status).toBe("written");
    expect(next[0].title).toBe("Paper A");
  });

  test("ignores late queued or converting events on finished rows", () => {
    const { rows } = enqueueRows(
      [],
      ["/p/written.pdf", "/p/skipped.pdf", "/p/error.pdf", "/p/cancelled.pdf"],
      (() => {
        let i = 0;
        return () => `fin-${++i}`;
      })(),
    );

    const finished = applyProgressBatch(rows, [
      {
        id: "fin-1",
        source: "/p/written.pdf",
        status: "written",
        note: "/v/Articles/written.md",
        title: "Written Paper",
        figures: 2,
        warnings: ["minor warning"],
        error: null,
      },
      {
        id: "fin-2",
        source: "/p/skipped.pdf",
        status: "skipped",
        note: "/v/Articles/skipped.md",
        title: "Skipped Paper",
        figures: 0,
        warnings: [],
        error: null,
      },
      {
        id: "fin-3",
        source: "/p/error.pdf",
        status: "error",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: "broken pdf",
      },
      {
        id: "fin-4",
        source: "/p/cancelled.pdf",
        status: "cancelled",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
    ]);

    // Late queued / converting events must not regress any finished row.
    const afterLate = applyProgressBatch(finished, [
      {
        id: "fin-1",
        source: "/p/written.pdf",
        status: "queued",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
      {
        id: "fin-2",
        source: "/p/skipped.pdf",
        status: "converting",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
      {
        id: "fin-3",
        source: "/p/error.pdf",
        status: "queued",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
      {
        id: "fin-4",
        source: "/p/cancelled.pdf",
        status: "converting",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
    ]);

    expect(afterLate).toBe(finished);
    expect(afterLate.map((r) => r.status)).toEqual([
      "written",
      "skipped",
      "error",
      "cancelled",
    ]);
    expect(afterLate[0].title).toBe("Written Paper");
    expect(afterLate[0].note).toBe("/v/Articles/written.md");
    expect(afterLate[2].error).toBe("broken pdf");

    // Out-of-order late event inside the same batch as the terminal event is also ignored.
    const { rows: fresh } = enqueueRows([], ["/p/race.pdf"], () => "race-1");
    const afterRace = applyProgressBatch(fresh, [
      {
        id: "race-1",
        source: "/p/race.pdf",
        status: "written",
        note: "/v/Articles/race.md",
        title: "Race Winner",
        figures: 1,
        warnings: [],
        error: null,
      },
      {
        id: "race-1",
        source: "/p/race.pdf",
        status: "queued",
        note: null,
        title: null,
        figures: null,
        warnings: [],
        error: null,
      },
    ]);
    expect(afterRace[0].status).toBe("written");
    expect(afterRace[0].title).toBe("Race Winner");
  });

  test("allows queued and converting events after explicit retry resets the row", () => {
    const { rows } = enqueueRows([], ["/p/fail.pdf"], () => "retry-1");
    const errored = applyProgressEvent(rows, {
      id: "retry-1",
      source: "/p/fail.pdf",
      status: "error",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: "boom",
    });

    // Explicit local retry resets row back to queued first.
    const retried = resetRowForRetry(errored, "retry-1");
    expect(retried[0].status).toBe("queued");
    expect(retried[0].error).toBeNull();

    const converting = applyProgressEvent(retried, {
      id: "retry-1",
      source: "/p/fail.pdf",
      status: "converting",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: null,
    });
    expect(converting[0].status).toBe("converting");

    const written = applyProgressEvent(converting, {
      id: "retry-1",
      source: "/p/fail.pdf",
      status: "written",
      note: "/v/Articles/fail.md",
      title: "Recovered",
      figures: 1,
      warnings: [],
      error: null,
    });
    expect(written[0].status).toBe("written");
    expect(written[0].title).toBe("Recovered");
  });

  test("tracks skipReason on skipped rows and clears it on retry", () => {
    const { rows } = enqueueRows([], ["/p/dup.pdf", "/p/amb.pdf"], (() => {
      let i = 0;
      return () => `s-${++i}`;
    })());

    const updated = applyProgressBatch(rows, [
      {
        id: "s-1",
        source: "/p/dup.pdf",
        status: "skipped",
        skipReason: "duplicate_in_batch",
        note: "/v/Articles/dup.md",
        title: null,
        figures: 0,
        warnings: ["duplicate PDF in this batch; already converted"],
        error: null,
      },
      {
        id: "s-2",
        source: "/p/amb.pdf",
        status: "skipped",
        skipReason: "ambiguous_note",
        note: "/v/Articles/a.md",
        title: null,
        figures: 0,
        warnings: ["multiple notes match this PDF; left all untouched: a.md, b.md"],
        error: null,
      },
    ]);

    expect(updated[0].skipReason).toBe("duplicate_in_batch");
    expect(updated[1].skipReason).toBe("ambiguous_note");

    const retried = resetRowForRetry(updated, "s-2");
    expect(retried[1].skipReason).toBeNull();
  });

  test("handles 5,000 rows in linear time", () => {
    const paths = Array.from({ length: 5000 }, (_, i) => `/bulk/paper-${i}.pdf`);
    let seq = 0;
    const { rows } = enqueueRows([], paths, () => `job-${++seq}`);
    expect(rows.length).toBe(5000);

    const events: ConversionProgressEvent[] = [];
    for (let i = 1; i <= 5000; i += 1) {
      const status =
        i <= 4000
          ? "written"
          : i <= 4500
            ? "skipped"
            : i <= 4800
              ? "error"
              : "cancelled";
      events.push({
        id: `job-${i}`,
        source: `/bulk/paper-${i - 1}.pdf`,
        status,
        note: status === "written" || status === "skipped" ? `/vault/Articles/p-${i}.md` : null,
        title: status === "written" ? `Paper ${i}` : null,
        figures: status === "written" ? 2 : null,
        warnings: [],
        error: status === "error" ? "broken pdf" : null,
      });
    }

    const start = performance.now();
    const afterBatch = applyProgressBatch(rows, events);
    const counts = countByStatus(afterBatch);
    const failed = failedRowItems(afterBatch);
    const retried = resetRowsForRetry(
      afterBatch,
      failed.map((f) => f.id),
    );
    const elapsed = performance.now() - start;

    expect(counts).toEqual({
      queued: 0,
      converting: 0,
      written: 4000,
      skipped: 500,
      error: 300,
      cancelled: 200,
    });
    expect(failed.length).toBe(300);
    expect(countByStatus(retried).queued).toBe(300);
    expect(countByStatus(retried).error).toBe(0);
    // O(rows + events) on 5,000 rows should complete well under 100 ms.
    expect(elapsed).toBeLessThan(200);
  });
});

describe("Portuguese UI strings", () => {
  test("pluralizes counts accurately", () => {
    expect(strings.queue.fileCount(1)).toBe("1 arquivo");
    expect(strings.queue.fileCount(4)).toBe("4 arquivos");
    expect(strings.queue.figureCount(0)).toBe("0 figuras");
    expect(strings.queue.figureCount(1)).toBe("1 figura");
    expect(strings.queue.figureCount(5)).toBe("5 figuras");
    expect(strings.notices.ignoredNonPdf(1)).toContain("1 arquivo");
    expect(strings.notices.ignoredNonPdf(3)).toContain("3 arquivos");
  });
});
