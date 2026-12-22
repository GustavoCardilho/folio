import { describe, expect, test } from "bun:test";

import { dropMessage, isNotePath, mergeDropAction, noteDropMessage, routeDrop } from "./drop";

test("dropped PDFs are offered, or lead to a destination first", () => {
  expect(dropMessage(1, true)).toEqual({ text: "Recebi 1 PDF. Quer que eu o transforme em nota?", action: "Converter" });
  expect(dropMessage(1200, true).text).toBe("Recebi 1.200 PDFs. Quer que eu os transforme em notas?");
  expect(dropMessage(1, false).text).toContain("Antes de converter");
  expect(dropMessage(2, false)).toEqual({
    text: "Recebi 2 PDFs. Você pode juntar em um só agora ou escolher onde guardar suas notas para converter.",
    action: "Escolher onde guardar",
  });
  expect(dropMessage(0, true).action).toBeNull();
});

test("two or more dropped PDFs also offer to merge", () => {
  expect(mergeDropAction(0)).toBeNull();
  expect(mergeDropAction(1)).toBeNull();
  expect(mergeDropAction(2)).toBe("Juntar em um só");
  expect(mergeDropAction(100)).toBe("Juntar em um só");
});

test("dropped notes are offered to the reader", () => {
  expect(["/a.MD", "/a.markdown", "/a.pdf", "/md"].map(isNotePath)).toEqual([true, true, false, false]);
  expect(noteDropMessage(3).text).toContain("3 notas");
});

describe("routeDrop", () => {
  test("hands an unclaimed PDF to the tool on screen, and nothing is offered", () => {
    for (const id of ["rotate-pdf", "organize-pdf", "watermark-pdf", "number-pages-pdf", "split-pdf"]) {
      expect(routeDrop(id, ["/d/A.PDF"])).toEqual({ files: ["/d/A.PDF"], rest: [], onlyFirst: false });
    }
  });

  test("a one-file tool takes the first PDF and leaves notes and folders to the offer", () => {
    expect(routeDrop("rotate-pdf", ["/d/n.md", "/d/a.pdf", "/d/b.pdf", "/d/folder"])).toEqual({
      files: ["/d/a.pdf"],
      rest: ["/d/n.md", "/d/folder"],
      onlyFirst: true,
    });
  });

  test("merge takes everything but notes, the notes reader only notes", () => {
    expect(routeDrop("merge-pdf", ["/a.pdf", "/dir", "/n.md"])).toEqual({
      files: ["/a.pdf", "/dir"],
      rest: ["/n.md"],
      onlyFirst: false,
    });
    expect(routeDrop("markdown-reader", ["/a.pdf", "/n.md"]).files).toEqual(["/n.md"]);
  });

  test("pages that are not tools offer everything", () => {
    expect(routeDrop(null, ["/a.pdf"])).toEqual({ files: [], rest: ["/a.pdf"], onlyFirst: false });
    expect(routeDrop("future-tool", ["/a.pdf"]).rest).toEqual(["/a.pdf"]);
  });
});
