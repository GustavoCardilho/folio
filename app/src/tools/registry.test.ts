import { describe, expect, test } from "bun:test";

import { CATEGORY_LABELS, toolsByCategory } from "./registry";
import type { AnimatedIcon, ToolCategory, ToolDefinition } from "./types";

const StubIcon = (() => null) as unknown as AnimatedIcon;

function makeTool(id: string, category: ToolCategory): ToolDefinition {
  return {
    id,
    name: id,
    tagline: id,
    category,
    icon: StubIcon,
    status: "ready",
  };
}

describe("tool categories", () => {
  test("includes edit and security categories with Portuguese labels", () => {
    expect(CATEGORY_LABELS.convert).toBe("Converter");
    expect(CATEGORY_LABELS.read).toBe("Ler");
    expect(CATEGORY_LABELS.organize).toBe("Organizar");
    expect(CATEGORY_LABELS.edit).toBe("Editar");
    expect(CATEGORY_LABELS.security).toBe("Segurança");
  });

  test("omits empty categories and preserves category order with 11 tools", () => {
    const eleven: ToolDefinition[] = [
      makeTool("pdf-to-markdown", "convert"),
      makeTool("markdown-reader", "read"),
      makeTool("pdf-reader", "read"),
      makeTool("merge-pdf", "organize"),
      makeTool("split-pdf", "organize"),
      makeTool("organize-pdf", "organize"),
      makeTool("rotate-pdf", "organize"),
      makeTool("watermark-pdf", "edit"),
      makeTool("number-pages-pdf", "edit"),
      makeTool("protect-pdf", "security"),
      makeTool("unlock-pdf", "security"),
    ];

    const groups = toolsByCategory(eleven);
    expect(groups.map((g) => g.label)).toEqual([
      "Converter",
      "Ler",
      "Organizar",
      "Editar",
      "Segurança",
    ]);
    expect(groups.map((g) => g.tools.length)).toEqual([1, 2, 4, 2, 2]);

    // Empty categories are never included.
    const partial = toolsByCategory([makeTool("pdf-to-markdown", "convert")]);
    expect(partial.map((g) => g.category)).toEqual(["convert"]);
  });
});
