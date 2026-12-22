import { describe, expect, test } from "bun:test";

import {
  canCoexist,
  computePanelLayout,
  DEFAULT_PANEL_SIZES,
  extractUpdatedSizes,
  MIN_CHAT_WIDTH,
  MIN_DOCUMENT_WIDTH,
  MIN_PAGE_WIDTH,
  popPanelNoteHistory,
  pushPanelNoteHistory,
  resolveCloseDocument,
  resolveOpenDocument,
  resolveSetChatOpen,
  resolveSidebarToggle,
  resolveWorkspace,
  sanitizePanelSizes,
  visiblePanels,
} from "./layout";

describe("sanitizePanelSizes", () => {
  test("falls back to defaults when missing or invalid", () => {
    expect(sanitizePanelSizes(undefined)).toEqual(DEFAULT_PANEL_SIZES);
    expect(sanitizePanelSizes({})).toEqual(DEFAULT_PANEL_SIZES);
    expect(sanitizePanelSizes({ document: Number.NaN, chat: Number.POSITIVE_INFINITY })).toEqual(
      DEFAULT_PANEL_SIZES,
    );
  });

  test("clamps out-of-range percentages", () => {
    expect(sanitizePanelSizes({ document: 5, chat: 95 })).toEqual({
      document: 15,
      chat: 65,
    });
    expect(sanitizePanelSizes({ document: 40, chat: 28 })).toEqual({
      document: 40,
      chat: 28,
    });
  });
});

describe("coexistence and replacement rules", () => {
  const threshold = MIN_PAGE_WIDTH + MIN_DOCUMENT_WIDTH + MIN_CHAT_WIDTH;

  test("allows document and chat together only when the page can stay at least 420px wide", () => {
    expect(canCoexist(760)).toBe(false);
    expect(canCoexist(1024)).toBe(false);
    expect(canCoexist(threshold - 1)).toBe(false);
    expect(canCoexist(threshold)).toBe(true);
    expect(canCoexist(1664)).toBe(true);
  });

  const doc = { kind: "pdf" as const, path: "/docs/a.pdf", page: 2 };
  const free = { open: true, pinned: false };
  const both = { document: doc, chatOpen: true, lastOpened: "document" as const };

  test("opening a document never closes the chat, nor the other way round", () => {
    const chat = { document: null, chatOpen: true, lastOpened: "chat" as const };
    expect(resolveOpenDocument(chat, doc)).toEqual(both);
    const alone = { document: doc, chatOpen: false, lastOpened: "document" as const };
    expect(resolveSetChatOpen(alone, true)).toEqual({ ...both, lastOpened: "chat" });
    expect(resolveSetChatOpen(both, false)).toEqual(alone);
    expect(resolveCloseDocument(both)).toEqual(chat);
  });

  test("collapses the sidebar first, only while both are open", () => {
    expect(resolveWorkspace(1280, free, true, true)).toEqual({
      mode: "columns",
      sidebarOpen: false,
      contentWidth: 1232,
    });
    expect(resolveWorkspace(1280, free, false, true).sidebarOpen).toBe(true);
    expect(resolveWorkspace(1296, free, true, true)).toEqual({
      mode: "columns",
      sidebarOpen: true,
      contentWidth: 1040,
    });
  });

  test("respects the sidebar the user chose meanwhile", () => {
    const reopened = resolveSidebarToggle(true, true);
    expect(resolveWorkspace(1280, reopened, true, true)).toEqual({
      mode: "cover",
      sidebarOpen: true,
      contentWidth: 1024,
    });
    const closed = resolveSidebarToggle(false, true);
    expect(resolveWorkspace(1280, closed, true, false).sidebarOpen).toBe(false);
  });

  test("then the document covers the page, and the chat stays", () => {
    expect(resolveWorkspace(1087, free, true, true).mode).toBe("cover");
    expect(resolveWorkspace(808, free, true, true).mode).toBe("cover");
    expect(resolveWorkspace(760, free, true, true).mode).toBe("cover");
    expect(visiblePanels(both, "cover")).toEqual({ document: doc, chatOpen: true });
  });

  test("only a very narrow window shows one, and closing it brings the other back", () => {
    expect(resolveWorkspace(807, free, true, true).mode).toBe("single");
    expect(resolveWorkspace(759, free, true, true).mode).toBe("single");
    expect(visiblePanels(both, "single")).toEqual({ document: doc, chatOpen: false });
    expect(visiblePanels(resolveCloseDocument(both), "single")).toEqual({
      document: null,
      chatOpen: true,
    });
    expect(visiblePanels({ ...both, lastOpened: "chat" }, "single")).toEqual({
      document: null,
      chatOpen: true,
    });
  });
});

describe("computePanelLayout", () => {
  test("gives 100% to the page when no side column is open", () => {
    const layout = computePanelLayout(1280, false, false, DEFAULT_PANEL_SIZES);
    expect(layout.page.defaultSize).toBe(100);
    expect(layout.document).toBeUndefined();
    expect(layout.chat).toBeUndefined();
  });

  test("keeps page at least 420px with one panel open at 760px and 1024px", () => {
    for (const width of [760, 1024, 1664]) {
      const layout = computePanelLayout(width, true, false, { document: 50, chat: 30 });
      expect(layout.document).toBeDefined();
      const totalDefault = layout.page.defaultSize + layout.document!.defaultSize;
      const totalMin = layout.page.minSize + layout.document!.minSize;
      expect(Math.round(totalDefault * 100) / 100).toBe(100);
      expect(totalMin).toBeLessThanOrEqual(100);
      expect((layout.page.defaultSize / 100) * width).toBeGreaterThanOrEqual(MIN_PAGE_WIDTH - 0.5);
    }
  });

  test("scales both panels on wide screens so saved large sizes never push page under 420px", () => {
    const layout = computePanelLayout(1200, true, true, { document: 55, chat: 40 });
    expect(layout.document).toBeDefined();
    expect(layout.chat).toBeDefined();
    const totalDefault =
      layout.page.defaultSize + layout.document!.defaultSize + layout.chat!.defaultSize;
    const totalMin = layout.page.minSize + layout.document!.minSize + layout.chat!.minSize;
    expect(Math.round(totalDefault * 100) / 100).toBe(100);
    expect(totalMin).toBeLessThanOrEqual(100);
    expect((layout.page.defaultSize / 100) * 1200).toBeGreaterThanOrEqual(MIN_PAGE_WIDTH - 0.5);
  });

  test("covering the page gives it no width and splits the rest", () => {
    for (const width of [760, 900, 1039]) {
      const layout = computePanelLayout(width, true, true, DEFAULT_PANEL_SIZES, "cover");
      expect(layout.page).toEqual({ defaultSize: 0, minSize: 0, maxSize: 0 });
      expect(layout.document!.defaultSize + layout.chat!.defaultSize).toBeCloseTo(100, 1);
      expect((layout.chat!.defaultSize / 100) * width).toBeGreaterThanOrEqual(MIN_CHAT_WIDTH - 0.5);
      expect((layout.document!.defaultSize / 100) * width).toBeGreaterThanOrEqual(MIN_DOCUMENT_WIDTH - 0.5);
    }
  });

  test("stays valid even on very narrow viewports without exceeding 100% minSize", () => {
    const layout = computePanelLayout(500, true, false, DEFAULT_PANEL_SIZES);
    const totalDefault = layout.page.defaultSize + layout.document!.defaultSize;
    const totalMin = layout.page.minSize + layout.document!.minSize;
    expect(Math.round(totalDefault * 100) / 100).toBe(100);
    expect(totalMin).toBeLessThanOrEqual(100);
    expect(layout.page.defaultSize).toBeGreaterThanOrEqual(layout.page.minSize);
    expect(layout.document!.defaultSize).toBeGreaterThanOrEqual(layout.document!.minSize);
  });
});

describe("extractUpdatedSizes", () => {
  test("updates only open panels and keeps closed panel sizes intact", () => {
    const next = extractUpdatedSizes(
      { document: 42, chat: 30 },
      { page: 52, document: 48 },
      true,
      false,
    );
    expect(next).toEqual({ document: 48, chat: 30 });

    const both = extractUpdatedSizes(
      { document: 42, chat: 30 },
      { page: 40, document: 35, chat: 25 },
      true,
      true,
    );
    expect(both).toEqual({ document: 35, chat: 25 });
  });
});

describe("panel note history", () => {
  test("pushes distinct paths, avoids consecutive duplicates, and pops cleanly", () => {
    let history = pushPanelNoteHistory([], "/a.md");
    history = pushPanelNoteHistory(history, "/a.md");
    expect(history).toEqual(["/a.md"]);

    history = pushPanelNoteHistory(history, "/b.md");
    history = pushPanelNoteHistory(history, "/c.md");
    expect(history).toEqual(["/a.md", "/b.md", "/c.md"]);

    expect(popPanelNoteHistory(history)).toEqual(["/a.md", "/b.md"]);
    expect(popPanelNoteHistory(["/a.md"])).toEqual(["/a.md"]);
  });

  test("caps history length to max", () => {
    let history: string[] = [];
    for (let i = 0; i < 60; i += 1) {
      history = pushPanelNoteHistory(history, `/n-${i}.md`, 50);
    }
    expect(history.length).toBe(50);
    expect(history[0]).toBe("/n-10.md");
    expect(history.at(-1)).toBe("/n-59.md");
  });
});
