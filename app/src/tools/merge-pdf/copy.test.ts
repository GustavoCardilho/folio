import { describe, expect, test } from "bun:test";

import { copy, formatBytes, formatMergeError, parseMergeError } from "./copy";
import type { MergeErrorCode } from "./types";

describe("formatMergeError", () => {
  const errorCodes: MergeErrorCode[] = [
    "no_inputs",
    "missing",
    "encrypted",
    "unreadable",
    "output_is_input",
    "write_failed",
    "busy",
    "internal",
  ];

  test("maps every non-cancelled MergeError code to an error in Folio's voice with detail", () => {
    for (const code of errorCodes) {
      const msg = formatMergeError({
        code,
        path: "/docs/relatorio.pdf",
        detail: "mupdf: something failed",
      });
      expect(msg.tone).toBe("error");
      expect(msg.text.length).toBeGreaterThan(10);
      expect(msg.detail).toBe("mupdf: something failed");
      // Brand guide: never put emojis on errors.
      expect(msg.text).not.toMatch(/[✨🎉📄]/);
    }
  });

  test("treats cancelled as info, never as an error", () => {
    const msg = formatMergeError({ code: "cancelled", path: null, detail: "cancelled by user" });
    expect(msg.tone).toBe("info");
    expect(msg.detail).toBeUndefined();
    expect(msg.text).toBe("Parei por aqui. Sua lista continua como estava.");
  });

  test("mentions the offending file name when provided", () => {
    const encrypted = formatMergeError({
      code: "encrypted",
      path: "C:\\Docs\\segredo.pdf",
      detail: null,
    });
    expect(encrypted.text).toContain("segredo.pdf");
    expect(encrypted.detail).toBeUndefined();
  });

  test("parses structured IPC errors and falls back to internal", () => {
    expect(
      parseMergeError({ code: "output_is_input", path: "/a.pdf", detail: "same path" }),
    ).toEqual({
      code: "output_is_input",
      path: "/a.pdf",
      detail: "same path",
    });

    expect(
      parseMergeError(JSON.stringify({ code: "write_failed", path: null, detail: "disk full" })),
    ).toEqual({
      code: "write_failed",
      path: null,
      detail: "disk full",
    });

    expect(parseMergeError(new Error("boom"))).toEqual({
      code: "internal",
      path: null,
      detail: "boom",
    });
  });
});

describe("formatting helpers", () => {
  test("formats byte sizes in pt-BR", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1536)).toBe("1,5 KB");
    expect(formatBytes(3.5 * 1024 * 1024)).toBe("3,5 MB");
  });

  test("formats signed input warnings without emoji", () => {
    const one = copy.signedWarning(["/docs/contrato.pdf"]);
    expect(one.text).toContain("contrato.pdf");
    expect(one.detail).toBeUndefined();

    const many = copy.signedWarning(["/a/um.pdf", "/b/dois.pdf"]);
    expect(many.text).toContain("2 arquivos");
    expect(many.detail).toBe("um.pdf, dois.pdf");
  });
});
