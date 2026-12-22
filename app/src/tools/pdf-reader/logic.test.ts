import { describe, expect, test } from "bun:test";

import {
  clampZoom,
  computePageScale,
  flattenSearchHits,
  parsePageInput,
  recordRecentPdf,
  removeRecentPdf,
  splitTextSegments,
  stepZoom,
  wrapSearchIndex,
} from "./logic";

describe("pdf-reader zoom and pagination logic", () => {
  test("computes fit-width and fixed zoom scales within 50%-400%", () => {
    expect(computePageScale({ width: 600, height: 800 }, 940, { kind: "fit" })).toBe(1.5);
    expect(computePageScale({ width: 600, height: 800 }, 200, { kind: "fit" })).toBe(0.5);
    expect(computePageScale({ width: 600, height: 800 }, 600, { kind: "fixed", scale: 5.5 })).toBe(
      4.0,
    );
    expect(clampZoom(0.1)).toBe(0.5);
  });

  test("steps zoom up and down through clean increments", () => {
    expect(stepZoom(1.0, 1)).toBe(1.25);
    expect(stepZoom(1.0, -1)).toBe(0.75);
    expect(stepZoom(4.0, 1)).toBe(4.0);
    expect(stepZoom(0.5, -1)).toBe(0.5);
  });

  test("parses page input cleanly and clamps upper bound", () => {
    expect(parsePageInput("3", 10)).toBe(3);
    expect(parsePageInput("99", 10)).toBe(10);
    expect(parsePageInput("0", 10)).toBeNull();
    expect(parsePageInput("abc", 10)).toBeNull();
  });
});

describe("pdf-reader search and safe link extraction", () => {
  test("flattens search hits in page order and wraps cursor", () => {
    const flat = flattenSearchHits([
      { page: 2, hits: [{ boxes: [{ x0: 0, y0: 0, x1: 10, y1: 10 }] }] },
      {
        page: 5,
        hits: [
          { boxes: [{ x0: 1, y0: 1, x1: 5, y1: 5 }] },
          { boxes: [{ x0: 2, y0: 2, x1: 6, y1: 6 }] },
        ],
      },
    ]);
    expect(flat.map((h) => [h.page, h.hitIndex])).toEqual([
      [2, 0],
      [5, 0],
      [5, 1],
    ]);
    expect(wrapSearchIndex(2, 1, 3)).toBe(0);
    expect(wrapSearchIndex(0, -1, 3)).toBe(2);
    expect(wrapSearchIndex(-1, 1, 0)).toBe(-1);
  });

  test("extracts only http/https/mailto links and treats javascript/HTML as plain text", () => {
    const segs = splitTextSegments(
      "Veja https://folio.example/docs, ou mailto:oi@folio.example. <script>alert(1)</script> javascript:alert(2)",
    );
    expect(segs).toEqual([
      { kind: "text", value: "Veja " },
      { kind: "link", value: "https://folio.example/docs", url: "https://folio.example/docs" },
      { kind: "text", value: ", ou " },
      { kind: "link", value: "mailto:oi@folio.example", url: "mailto:oi@folio.example" },
      { kind: "text", value: ". <script>alert(1)</script> javascript:alert(2)" },
    ]);
  });

  test("deduplicates and caps recent PDFs without storing secrets", () => {
    let list = recordRecentPdf([], "/docs/a.pdf", 4, 100, 2);
    list = recordRecentPdf(list, "/docs/b.pdf", 8, 200, 2);
    list = recordRecentPdf(list, "/docs/a.pdf", 4, 300, 2);
    expect(list.map((r) => r.path)).toEqual(["/docs/a.pdf", "/docs/b.pdf"]);

    list = recordRecentPdf(list, "/docs/c.pdf", 2, 400, 2);
    expect(list.map((r) => r.path)).toEqual(["/docs/c.pdf", "/docs/a.pdf"]);

    list = removeRecentPdf(list, "/docs/c.pdf");
    expect(list.map((r) => r.path)).toEqual(["/docs/a.pdf"]);
  });
});
