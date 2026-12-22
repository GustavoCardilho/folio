import { describe, expect, test } from "bun:test";

import {
  appendSortedPaths,
  applyInspectResults,
  chunkArray,
  compareNatural,
  ensurePdfExtension,
  indexFromPointerY,
  markPathProblem,
  moveRow,
  removeProblemRows,
  removeRow,
  removeRowsByIds,
  resolveSavePdfPath,
  reverseRows,
  sortRowsByName,
  splitPath,
  suggestOutputPath,
  summarizeList,
} from "./list";
import type { MergeRow } from "./types";

function makeIdCounter() {
  let n = 0;
  return () => `row-${++n}`;
}

describe("path helpers", () => {
  test("splits POSIX and Windows paths cleanly", () => {
    expect(splitPath("/home/alice/docs/cap 2.pdf")).toEqual({
      dir: "/home/alice/docs",
      folder: "docs",
      fileName: "cap 2.pdf",
      sep: "/",
    });
    expect(splitPath("C:\\Users\\Alice\\Artigos\\cap 2.pdf")).toEqual({
      dir: "C:\\Users\\Alice\\Artigos",
      folder: "Artigos",
      fileName: "cap 2.pdf",
      sep: "\\",
    });
    expect(splitPath("/cap.pdf")).toEqual({
      dir: "/",
      folder: "/",
      fileName: "cap.pdf",
      sep: "/",
    });
    expect(splitPath("C:\\cap.pdf")).toEqual({
      dir: "C:\\",
      folder: "C:\\",
      fileName: "cap.pdf",
      sep: "\\",
    });
    expect(splitPath("cap.pdf")).toEqual({
      dir: "",
      folder: "",
      fileName: "cap.pdf",
      sep: "/",
    });
  });

  test("suggests output name in first file's folder across POSIX and Windows", () => {
    expect(suggestOutputPath("/home/alice/docs/relatorio.pdf")).toBe(
      "/home/alice/docs/relatorio (mesclado).pdf",
    );
    expect(suggestOutputPath("C:\\Users\\Alice\\Relatório.PDF")).toBe(
      "C:\\Users\\Alice\\Relatório (mesclado).pdf",
    );
    expect(suggestOutputPath("/relatorio.pdf")).toBe("/relatorio (mesclado).pdf");
    expect(suggestOutputPath("C:\\relatorio.pdf")).toBe("C:\\relatorio (mesclado).pdf");
    expect(suggestOutputPath("relatorio.pdf")).toBe("relatorio (mesclado).pdf");
  });

  test("ensures .pdf extension without duplicating it", () => {
    expect(ensurePdfExtension("/tmp/out")).toBe("/tmp/out.pdf");
    expect(ensurePdfExtension("/tmp/out.pdf")).toBe("/tmp/out.pdf");
    expect(ensurePdfExtension("C:\\out.PDF")).toBe("C:\\out.PDF");
  });

  test("reopens save dialog with completed .pdf name as often as needed", async () => {
    const seen: string[] = [];
    const answers = ["/out/tese", "/out/tese-v2", "/out/tese-v2.pdf"];
    const result = await resolveSavePdfPath("/out/cap 1 (mesclado).pdf", async (defaultPath) => {
      seen.push(defaultPath);
      return answers.shift() ?? null;
    });
    expect(result).toBe("/out/tese-v2.pdf");
    expect(seen).toEqual([
      "/out/cap 1 (mesclado).pdf",
      "/out/tese.pdf",
      "/out/tese-v2.pdf",
    ]);

    const cancelled = await resolveSavePdfPath("/out/a (mesclado).pdf", async () => null);
    expect(cancelled).toBeNull();
  });

  test("clamps pointer Y to scroll box bounds when computing drag target index", () => {
    // Scroll box 100..400, scrollTop 0, stride 70, 300 rows -> visible rows 0..4
    expect(indexFromPointerY(10, 100, 400, 0, 70, 300)).toBe(0);
    expect(indexFromPointerY(900, 100, 400, 0, 70, 300)).toBe(4);
    expect(indexFromPointerY(900, 100, 400, 700, 70, 300)).toBe(14);
  });
});

describe("natural ordering and appending", () => {
  test("orders numbers naturally (cap 2 before cap 10)", () => {
    const sorted = ["cap 10.pdf", "cap 2.pdf", "cap 1.pdf", "cap 20.pdf"].sort(compareNatural);
    expect(sorted).toEqual(["cap 1.pdf", "cap 2.pdf", "cap 10.pdf", "cap 20.pdf"]);
  });

  test("appends each new group sorted naturally and allows duplicate paths with distinct ids", () => {
    const nextId = makeIdCounter();
    const first = appendSortedPaths([], ["/d/cap 10.pdf", "/d/cap 2.pdf"], nextId);
    expect(first.rows.map((r) => r.fileName)).toEqual(["cap 2.pdf", "cap 10.pdf"]);

    const second = appendSortedPaths(first.rows, ["/d/cap 2.pdf", "/d/a.pdf"], nextId);
    expect(second.rows.map((r) => r.fileName)).toEqual([
      "cap 2.pdf",
      "cap 10.pdf",
      "a.pdf",
      "cap 2.pdf",
    ]);
    expect(new Set(second.rows.map((r) => r.id)).size).toBe(4);
  });
});

describe("inspect_pdfs result matching", () => {
  test("matches by row id even after rows were reordered, removed or duplicated", () => {
    const nextId = makeIdCounter();
    const { rows: initial } = appendSortedPaths(
      [],
      ["/d/a.pdf", "/d/b.pdf", "/d/a.pdf"],
      nextId,
    );
    const [r1, r2, r3] = initial;

    // Reorder and remove middle row before inspect results arrive.
    const reordered = moveRow(removeRow(initial, r2.id), 1, 0); // [r3, r1]

    const updated = applyInspectResults(reordered, [
      { id: r1.id, summary: { path: r1.path, pages: 5, bytes: 1000, problem: null } },
      { id: r2.id, summary: { path: r2.path, pages: 99, bytes: 9999, problem: null } },
      { id: r3.id, summary: { path: r3.path, pages: null, bytes: 200, problem: "encrypted" } },
    ]);

    expect(updated.map((r) => r.id)).toEqual([r3.id, r1.id]);
    expect(updated[0]).toMatchObject({ id: r3.id, inspecting: false, pages: null, problem: "encrypted" });
    expect(updated[1]).toMatchObject({ id: r1.id, inspecting: false, pages: 5, bytes: 1000, problem: null });
  });

  test("ignores results after list was cleared and returns same reference when unchanged", () => {
    const cleared: MergeRow[] = [];
    const updated = applyInspectResults(cleared, [
      { id: "row-1", summary: { path: "/a.pdf", pages: 3, bytes: 500, problem: null } },
    ]);
    expect(updated).toBe(cleared);
  });

  test("handles 5,000 rows in linear time", () => {
    const nextId = makeIdCounter();
    const paths = Array.from({ length: 5000 }, (_, i) => `/pdfs/doc-${i + 1}.pdf`);
    const t0 = performance.now();
    const { rows } = appendSortedPaths([], paths, nextId);
    const chunks = chunkArray(rows, 100);
    let current = rows;
    for (const chunk of chunks) {
      current = applyInspectResults(
        current,
        chunk.map((r) => ({
          id: r.id,
          summary: { path: r.path, pages: 4, bytes: 2048, problem: null },
        })),
      );
    }
    const stats = summarizeList(current);
    const elapsed = performance.now() - t0;

    expect(stats).toEqual({
      total: 5000,
      inspecting: 0,
      problems: 0,
      pages: 20000,
      bytes: 5000 * 2048,
      canMerge: true,
      blockReason: null,
    });
    expect(elapsed).toBeLessThan(500);
  });
});

describe("reordering, sorting, removing and readiness", () => {
  test("moves, sorts by name, reverses and removes problem rows", () => {
    const nextId = makeIdCounter();
    let { rows } = appendSortedPaths(
      [],
      ["/b/doc 10.pdf", "/a/doc 2.pdf", "/c/bad.pdf"],
      nextId,
    );
    rows = applyInspectResults(rows, [
      { id: rows[0].id, summary: { path: rows[0].path, pages: 2, bytes: 100, problem: null } },
      { id: rows[1].id, summary: { path: rows[1].path, pages: 3, bytes: 200, problem: null } },
      { id: rows[2].id, summary: { path: rows[2].path, pages: null, bytes: 50, problem: "unreadable" } },
    ]);

    expect(summarizeList(rows)).toMatchObject({ canMerge: false, blockReason: "problems", problems: 1 });

    const clean = removeProblemRows(rows);
    expect(clean.map((r) => r.fileName)).toEqual(["doc 2.pdf", "doc 10.pdf"]);
    expect(summarizeList(clean)).toMatchObject({ canMerge: true, blockReason: null, pages: 5, bytes: 300 });

    const reversed = reverseRows(clean);
    expect(reversed.map((r) => r.fileName)).toEqual(["doc 10.pdf", "doc 2.pdf"]);

    const sorted = sortRowsByName(reversed);
    expect(sorted.map((r) => r.fileName)).toEqual(["doc 2.pdf", "doc 10.pdf"]);

    const moved = moveRow(sorted, 0, 1);
    expect(moved.map((r) => r.fileName)).toEqual(["doc 10.pdf", "doc 2.pdf"]);
  });

  test("blocks merge when fewer than two files, expanding, or still inspecting", () => {
    const nextId = makeIdCounter();
    const { rows } = appendSortedPaths([], ["/a.pdf"], nextId);
    expect(summarizeList(rows)).toMatchObject({ canMerge: false, blockReason: "inspecting" });

    const readyOne = applyInspectResults(rows, [
      { id: rows[0].id, summary: { path: "/a.pdf", pages: 1, bytes: 10, problem: null } },
    ]);
    expect(summarizeList(readyOne)).toMatchObject({ canMerge: false, blockReason: "need_two" });

    const { rows: two } = appendSortedPaths(readyOne, ["/b.pdf"], nextId);
    const readyTwo = applyInspectResults(two, [
      { id: two[1].id, summary: { path: "/b.pdf", pages: 2, bytes: 20, problem: null } },
    ]);
    expect(summarizeList(readyTwo, false)).toMatchObject({ canMerge: true, blockReason: null });
    expect(summarizeList(readyTwo, true)).toMatchObject({ canMerge: false, blockReason: "expanding" });
  });

  test("removes rows by id set purely without touching other rows", () => {
    const nextId = makeIdCounter();
    const { rows } = appendSortedPaths([], ["/a.pdf", "/b.pdf", "/c.pdf"], nextId);
    const remaining = removeRowsByIds(rows, new Set([rows[0].id, rows[2].id]));
    expect(remaining.map((r) => r.fileName)).toEqual(["b.pdf"]);
    expect(removeRowsByIds(rows, new Set(["unknown"]))).toBe(rows);
  });

  test("marks rows matching a failed path during merge", () => {
    const nextId = makeIdCounter();
    const { rows } = appendSortedPaths([], ["/a.pdf", "/b.pdf"], nextId);
    const marked = markPathProblem(rows, "/b.pdf", "missing");
    expect(marked[0].problem).toBeNull();
    expect(marked[1].problem).toBe("missing");
    expect(marked[1].inspecting).toBe(false);
  });
});
