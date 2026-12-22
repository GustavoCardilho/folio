import { expect, test } from "bun:test";

import { runErrorText } from "./run-errors";

test("errors of a run are said in words, with the rest as small print", () => {
  expect(runErrorText("encrypted: a.pdf")).toEqual({
    text: "Este PDF tem senha. Ponha o passo “Tirar a senha” antes.",
    detail: "a.pdf",
  });
  expect(runErrorText("AI error: signed_out").text).toContain("desconectada");
  expect(runErrorText("file access error: Permission denied")).toMatchObject({ detail: "Permission denied" });
  expect(runErrorText("AI call limit reached (50 calls per run)").text).toContain("limite de pedidos");
  expect(runErrorText("toString: x")).toEqual({ text: "Este passo não deu certo.", detail: "toString: x" });
});
