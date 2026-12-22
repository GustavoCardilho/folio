import { describe, expect, test } from "bun:test";

import {
  addSpanToRangeText,
  buildThumbnailHighlights,
  formatPagesAsRanges,
  parseSelectedPages,
  togglePageInRangeText,
} from "./logic";

describe("split-pdf thumbnail range helpers", () => {
  test("parses valid ranges including open-ended ones and rejects invalid text", () => {
    expect(Array.from(parseSelectedPages("1-3, 5, 8-", 10) ?? [])).toEqual([1, 2, 3, 5, 8, 9, 10]);
    expect(parseSelectedPages("", 10)?.size).toBe(0);
    expect(parseSelectedPages("1-3, foo", 10)).toBeNull();
    expect(parseSelectedPages("9-4", 10)).toBeNull();
    expect(parseSelectedPages("12", 10)).toBeNull();
  });

  test("formats sorted consecutive pages into compact ranges", () => {
    expect(formatPagesAsRanges([5, 1, 2, 3, 8, 9, 10])).toBe("1-3, 5, 8-10");
    expect(formatPagesAsRanges([])).toBe("");
  });

  test("toggles pages and adds shift-click spans cleanly", () => {
    expect(togglePageInRangeText("", 2, 10)).toBe("2");
    expect(togglePageInRangeText("2", 3, 10)).toBe("2-3");
    expect(togglePageInRangeText("1-3, 5", 2, 10)).toBe("1, 3, 5");
    expect(addSpanToRangeText("1", 4, 6, 10)).toBe("1, 4-6");
    expect(addSpanToRangeText("1", 6, 4, 10)).toBe("1, 4-6");
  });

  test("builds thumbnail badges from planned parts", () => {
    const { selected, badges } = buildThumbnailHighlights(
      [
        { name: "doc - páginas 1-2.pdf", ranges: [{ start: 1, end: 2 }], pageCount: 2 },
        { name: "doc - página 4.pdf", ranges: [{ start: 4, end: 4 }], pageCount: 1 },
      ],
      "ranges",
    );
    expect(Array.from(selected)).toEqual([1, 2, 4]);
    expect(badges.get(1)?.label).toBe("Parte 1");
    expect(badges.get(1)?.tone).toBe("part-1");
    expect(badges.get(4)?.label).toBe("Parte 2");
    expect(badges.get(4)?.tone).toBe("part-2");
    expect(badges.get(4)?.tone).not.toBe("muted");

    const extract = buildThumbnailHighlights(
      [{ name: "doc - páginas 1-2.pdf", ranges: [{ start: 1, end: 2 }], pageCount: 2 }],
      "extract",
    );
    expect(extract.badges.get(1)?.label).toBe("Extrair");
  });
});
