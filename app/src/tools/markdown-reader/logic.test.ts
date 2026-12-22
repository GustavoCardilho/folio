import { describe, expect, test } from "bun:test";

import { filterNotes, formatAuthors, formatDate, indexNotes, moveActive, visibleRange } from "./note-list";
import { classifyImage, classifyLink, classifyWikiLink } from "./links";
import { headingId, splitTitle } from "./text";
import type { NoteSummary } from "./types";

describe("links", () => {
  test("only web, mail, anchors and notes lead somewhere", () => {
    expect(classifyLink("https://a.b/c")).toEqual({ kind: "external", url: "https://a.b/c" });
    expect(classifyLink("MAILTO:a@b.c").kind).toBe("external");
    expect(classifyLink("#nota-fn-1")).toEqual({ kind: "anchor", id: "nota-fn-1" });
    expect(classifyLink("sub/a%20b.md#Part%201")).toEqual({ kind: "note", target: "sub/a b.md", heading: "Part 1" });
    expect(classifyLink("../other")).toEqual({ kind: "note", target: "../other", heading: null });
    expect(classifyLink("100%.md")).toEqual({ kind: "note", target: "100%.md", heading: null });
    for (const bad of ["javascript:alert(1)", " JavaScript:x", "file:///etc/passwd", "data:text/html,x", "//host/a.md", "\\\\host\\a.md", "a.exe", "", "#", undefined]) {
      expect(classifyLink(bad)).toEqual({ kind: "none" });
    }
  });

  test("wikilinks keep dots and percent signs", () => {
    expect(classifyWikiLink("v1.2 100%25#A b")).toEqual({ kind: "note", target: "v1.2 100%25", heading: "A b" });
    expect(classifyWikiLink("#Part")).toEqual({ kind: "anchor", id: "Part" });
    expect(classifyWikiLink("#")).toEqual({ kind: "none" });
  });

  test("images", () => {
    expect(classifyImage("assets/a.png")).toEqual({ kind: "file", target: "assets/a.png" });
    expect(classifyImage("C:\\a.png").kind).toBe("file"); // Rust decides
    expect(classifyImage("data:image/png;base64,AA").kind).toBe("data");
    for (const src of ["https://a.b/c.png", "//a.b/c.png", "file:///a.png", "data:image/svg+xml,x"]) {
      expect(classifyImage(src).kind).toBe("remote");
    }
  });
});

describe("title", () => {
  test("a leading h1 leaves the body", () => {
    expect(splitTitle("\n# A *b*\n\ntext")).toEqual({ title: "# A *b*", body: "\ntext" });
    expect(splitTitle("\r\n\r\n# A\r\ntext")).toEqual({ title: "# A", body: "text" });
    expect(splitTitle("# A")).toEqual({ title: "# A", body: "" });
  });

  test("anything else stays", () => {
    for (const body of ["", "text\n# A", "## A", "    # code", "#tag", "# A[^1]\n", "```\n# a\n```"]) {
      expect(splitTitle(body)).toEqual({ title: null, body });
    }
  });

  test("heading ids match links written in other styles", () => {
    expect(headingId("2.1 Padronização de Metadados")).toBe("s-2-1-padronizacao-de-metadados");
    expect(headingId("2-1-padronização--de-metadados")).toBe("s-2-1-padronizacao-de-metadados");
  });
});

describe("library", () => {
  const note = (title: string, extra: Partial<NoteSummary> = {}): NoteSummary => ({
    path: `/v/${title}.md`,
    fileName: `${title}.md`,
    folder: "",
    title,
    authors: [],
    year: null,
    modifiedMs: 0,
    ...extra,
  });

  test("the filter ignores accents and case and needs every word", () => {
    const index = indexNotes([note("Preservação Digital", { authors: ["Camila"], year: "2024" }), note("Outra")]);
    const titles = (query: string) => filterNotes(index, query).map((n) => n.title);
    expect(titles("PRESERVACAO")).toEqual(["Preservação Digital"]);
    expect(titles("camila 2024")).toEqual(["Preservação Digital"]);
    expect(titles("camila outra")).toEqual([]);
    expect(titles("  ")).toHaveLength(2);
  });

  test("the visible range stays inside the list", () => {
    expect(visibleRange(0, 600, 60, 5000)).toEqual({ start: 0, end: 19 });
    expect(visibleRange(60_000, 600, 60, 5000)).toEqual({ start: 992, end: 1019 });
    expect(visibleRange(299_400, 600, 60, 5000)).toEqual({ start: 4982, end: 5000 });
    expect(visibleRange(299_400, 600, 60, 3)).toEqual({ start: 2, end: 3 }); // the list just shrank
    expect(visibleRange(0, 600, 60, 0)).toEqual({ start: 0, end: 0 });
  });

  test("navigation keys", () => {
    expect(moveActive("ArrowDown", 0, 3, 10)).toBe(1);
    expect(moveActive("ArrowUp", 0, 3, 10)).toBe(0);
    expect(moveActive("PageDown", 1, 5, 10)).toBe(4);
    expect(moveActive("End", 0, 5, 10)).toBe(4);
    expect(moveActive("a", 0, 5, 10)).toBeNull();
    expect(moveActive("Home", 0, 0, 10)).toBeNull();
  });

  test("dates and authors", () => {
    const now = new Date(2026, 5, 15, 0, 30).getTime();
    expect(formatDate(new Date(2026, 5, 15, 0, 1).getTime(), now)).toBe("hoje");
    expect(formatDate(new Date(2026, 5, 14, 23, 59).getTime(), now)).toBe("ontem");
    expect(formatDate(new Date(2026, 2, 12).getTime(), now)).toMatch(/^12 de mar/);
    expect(formatDate(new Date(2024, 2, 12).getTime(), now)).toContain("2024");
    expect(formatAuthors(["A", "B"])).toBe("A, B");
    expect(formatAuthors(["A", "B", "C", "D"])).toBe("A, B e mais 2");
  });
});
