import { describe, expect, test } from "bun:test";

import { DEFAULT_TOOL_OPTIONS, sanitizeToolOptions } from "./preferences";

describe("sanitizeToolOptions", () => {
  test("returns defaults on missing or invalid input", () => {
    expect(sanitizeToolOptions(undefined)).toEqual(DEFAULT_TOOL_OPTIONS);
    expect(sanitizeToolOptions({ watermark: { opacity: 99, color: "red", position: "bogus" } }))
      .toEqual({
        rotate: DEFAULT_TOOL_OPTIONS.rotate,
        watermark: {
          ...DEFAULT_TOOL_OPTIONS.watermark,
          opacity: 1,
        },
        numberPages: DEFAULT_TOOL_OPTIONS.numberPages,
      });
  });

  test("preserves valid options and strips unexpected keys like file paths or passwords", () => {
    const clean = sanitizeToolOptions({
      rotate: { scope: "selected", turn: "left", password: "secret", path: "/a.pdf" },
      watermark: {
        contentKind: "image",
        text: "RASCUNHO",
        opacity: 0.4,
        angle: -30,
        size: 120,
        color: "#d74a21",
        position: "tiled",
        layer: "under",
        imagePath: "/secret/logo.png",
      },
      numberPages: {
        position: "topRight",
        template: "Página {n}",
        startNumber: 3,
        skipCover: true,
        size: 12,
        margin: 30,
        color: "#112233",
      },
    });

    expect(clean.rotate).toEqual({ scope: "selected", turn: "left" });
    expect(clean.watermark).toEqual({
      contentKind: "image",
      text: "RASCUNHO",
      opacity: 0.4,
      angle: -30,
      size: 120,
      color: "#d74a21",
      position: "tiled",
      layer: "under",
    });
    expect("imagePath" in clean.watermark).toBe(false);
    expect("password" in clean.rotate).toBe(false);
    expect(clean.numberPages).toEqual({
      position: "topRight",
      template: "Página {n}",
      startNumber: 3,
      skipCover: true,
      size: 12,
      margin: 30,
      color: "#112233",
    });
  });
});
