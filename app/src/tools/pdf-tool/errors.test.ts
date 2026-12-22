import { describe, expect, test } from "bun:test";

import {
  formatPdfToolError,
  formatRangeError,
  isPdfPath,
  parsePdfToolError,
  pdfStem,
  suggestToolOutputPath,
  validateNewPassword,
} from "./errors";

describe("pdf-tool errors and path helpers", () => {
  test("parses structured IPC errors and defaults unknown values to internal", () => {
    const parsed = parsePdfToolError({
      code: "range_out_of_bounds",
      part: "12-",
      page: 12,
      pages: 10,
    });
    expect(parsed.code).toBe("range_out_of_bounds");
    expect(parsed.part).toBe("12-");
    expect(parsed.page).toBe(12);
    expect(parsed.pages).toBe(10);

    const fromJson = parsePdfToolError(JSON.stringify({ code: "restricted", path: "/a.pdf" }));
    expect(fromJson.code).toBe("restricted");
    expect(fromJson.path).toBe("/a.pdf");

    const fallback = parsePdfToolError("boom");
    expect(fallback.code).toBe("internal");
    expect(fallback.detail).toBe("boom");
  });

  test("formats range errors in plain Portuguese naming the offending part", () => {
    expect(
      formatRangeError(parsePdfToolError({ code: "range_invalid_part", part: "abc" })),
    ).toContain("abc");
    expect(
      formatRangeError(
        parsePdfToolError({ code: "range_out_of_bounds", part: "9", page: 9, pages: 5 }),
      ),
    ).toContain("9");
    expect(
      formatRangeError(
        parsePdfToolError({ code: "range_reversed", part: "7-4", start: 7, end: 4 }),
      ),
    ).toContain("7-4");
    expect(
      formatRangeError(parsePdfToolError({ code: "too_many_parts", count: 2001, max: 2000 })),
    ).toContain("2.000");
  });

  test("handles restricted and wrong_password cleanly without echoing secrets", () => {
    const restricted = formatPdfToolError(parsePdfToolError({ code: "restricted" }));
    expect(restricted.tone).toBe("info");
    expect(restricted.text).toContain("permissões");

    const wrong = formatPdfToolError(parsePdfToolError({ code: "wrong_password" }));
    expect(wrong.tone).toBe("error");
    expect(wrong.text).toContain("Senha incorreta");

    const cancelled = formatPdfToolError(parsePdfToolError({ code: "cancelled" }));
    expect(cancelled.tone).toBe("info");
  });

  test("validates new passwords for length, UTF-8 byte cap, NUL and confirmation", () => {
    expect(validateNewPassword("abc", "abc")).toEqual({
      ok: false,
      field: "password",
      message: "Use pelo menos 4 caracteres.",
    });
    expect(validateNewPassword("abcd", "abce")).toEqual({
      ok: false,
      field: "confirm",
      message: "As duas senhas não conferem.",
    });
    expect(validateNewPassword("ab\0cd", "ab\0cd").ok).toBe(false);
    expect(validateNewPassword("é".repeat(64), "é".repeat(64)).ok).toBe(false);
    expect(validateNewPassword("senha-segura", "senha-segura")).toEqual({ ok: true });
  });

  test("suggests output paths across POSIX and Windows and checks .pdf extensions", () => {
    expect(suggestToolOutputPath("/docs/relatorio.pdf", "protegido")).toBe(
      "/docs/relatorio (protegido).pdf",
    );
    expect(suggestToolOutputPath("C:\\Docs\\manual.PDF", "desbloqueado")).toBe(
      "C:\\Docs\\manual (desbloqueado).pdf",
    );
    expect(pdfStem("/docs/Relatório.pdf")).toBe("Relatório");
    expect(isPdfPath("/a/b.PDF")).toBe(true);
    expect(isPdfPath("/a/b.md")).toBe(false);
  });
});
