import { describe, expect, test } from "bun:test";
import { strings } from "./i18n.ts";
import {
  applyProgressEvent,
  basename,
  clearFinishedRows,
  createInitialState,
  DEFAULT_FOLDER,
  enqueueRows,
  isPdfPath,
  partitionPdfPaths,
  resetRowForRetry,
} from "./state.ts";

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

  test("enqueues rows, applies progress events, retries errors, and clears finished", () => {
    let seq = 0;
    const nextId = () => `id-${++seq}`;

    const { rows: queued, items } = enqueueRows(
      [],
      ["/papers/a.pdf", "/papers/b.pdf"],
      nextId,
    );
    expect(items).toEqual([
      { id: "id-1", path: "/papers/a.pdf" },
      { id: "id-2", path: "/papers/b.pdf" },
    ]);
    expect(queued.map((r) => [r.id, r.status])).toEqual([
      ["id-1", "queued"],
      ["id-2", "queued"],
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

    const written = applyProgressEvent(converting, {
      id: "id-1",
      source: "/papers/a.pdf",
      status: "written",
      note: "/vault/Articles/Estudo.md",
      title: "Estudo sobre Redes",
      figures: 3,
      warnings: ["caption missing for fig-2"],
      error: null,
    });
    const row1 = written.find((r) => r.id === "id-1")!;
    expect(row1.status).toBe("written");
    expect(row1.title).toBe("Estudo sobre Redes");
    expect(row1.figures).toBe(3);
    expect(row1.warnings).toEqual(["caption missing for fig-2"]);
    expect(row1.note).toBe("/vault/Articles/Estudo.md");

    const errored = applyProgressEvent(written, {
      id: "id-2",
      source: "/papers/b.pdf",
      status: "error",
      note: null,
      title: null,
      figures: null,
      warnings: [],
      error: "convert is not wired yet",
    });
    expect(errored.find((r) => r.id === "id-2")?.error).toBe(
      "convert is not wired yet",
    );

    const retried = resetRowForRetry(errored, "id-2");
    expect(retried.find((r) => r.id === "id-2")?.status).toBe("queued");
    expect(retried.find((r) => r.id === "id-2")?.error).toBeNull();

    // Clearing finished removes id-1 (written) and keeps id-2 (queued)
    const remaining = clearFinishedRows(retried);
    expect(remaining.map((r) => r.id)).toEqual(["id-2"]);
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
