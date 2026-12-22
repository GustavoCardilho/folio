import { describe, expect, test } from "bun:test";

import { COALESCE_MS, MAX_UNDO, record, redo, rewrite, startHistory, undo } from "./history";
import { isKnownVariable, parseTemplate, plainTemplate, variableLabel, writeTemplate } from "./template-text";

describe("text with information in it", () => {
  test("goes back and forth unchanged", () => {
    for (const text of ["", "a", "{{date}}", "Resumo - {{file.stem}} de {{step.ask}}!", "{{a", "}} {{}}"]) {
      expect(writeTemplate(parseTemplate(text))).toBe(text);
    }
    expect(writeTemplate(parseTemplate("{n} de {total}", "numbering"), "numbering")).toBe("{n} de {total}");
  });
  test("is shown with names, never as written", () => {
    const title = (id: string) => (id === "ask" ? "Resumir" : undefined);
    expect(plainTemplate("{{file.name}}: {{step.ask}}", title)).toBe("[nome do arquivo]: [resposta de Resumir]");
    expect(variableLabel("step.gone", title)).toBe("resposta de um passo que não existe mais");
    expect(variableLabel("toString")).toBe("informação desconhecida");
    expect(isKnownVariable("toString")).toBe(false);
  });
});

describe("undo and redo", () => {
  test("typing in one field is one step, two fields are two", () => {
    let h = startHistory("");
    h = record(h, "a", "name", 1_000);
    h = record(h, "ab", "name", 1_200);
    h = record(h, "ab!", "other", 1_300);
    h = record(h, "ab!!", "other", 1_300 + COALESCE_MS);
    expect(h.past).toEqual(["", "ab", "ab!"]);
    expect(undo(undo(h)).present).toBe("ab");
    expect(redo(undo(h)).present).toBe("ab!!");
  });
  test("a new edit drops what was undone, and nothing happens at the ends", () => {
    const h = record(undo(record(startHistory(1), 2)), 3);
    expect(redo(h)).toBe(h);
    expect(undo(startHistory(1)).present).toBe(1);
  });
  test("keeps a bounded past, and a switch changes every version", () => {
    let h = startHistory({ n: 0, on: false });
    for (let n = 1; n < 150; n += 1) h = record(h, { n, on: false });
    expect(h.past).toHaveLength(MAX_UNDO);
    expect(undo(rewrite(h, (v) => ({ ...v, on: true }))).present).toEqual({ n: 148, on: true });
  });
});
