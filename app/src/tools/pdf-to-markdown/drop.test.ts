import { expect, test } from "bun:test";

import { dropMessage, isNotePath, noteDropMessage } from "./drop";

test("dropped PDFs are offered, or lead to a destination first", () => {
  expect(dropMessage(1, true)).toEqual({ text: "Recebi 1 PDF. Quer que eu o transforme em nota?", action: "Converter" });
  expect(dropMessage(1200, true).text).toBe("Recebi 1.200 PDFs. Quer que eu os transforme em notas?");
  expect(dropMessage(2, false).action).toBe("Escolher onde guardar");
  expect(dropMessage(0, true).action).toBeNull();
});

test("dropped notes are offered to the reader", () => {
  expect(["/a.MD", "/a.markdown", "/a.pdf", "/md"].map(isNotePath)).toEqual([true, true, false, false]);
  expect(noteDropMessage(3).text).toContain("3 notas");
});
