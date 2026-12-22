import { expect, test } from "bun:test";

import { dropMessage, isNotePath, mergeDropAction, noteDropMessage } from "./drop";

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
