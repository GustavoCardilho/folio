import { describe, expect, test } from "bun:test";

import type { FolioMessage } from "./folio";
import { autoDismissDelay, expressionForTone, groupMessages, unreadMessages } from "./feed";

function msg(id: string, createdAt: number, extra: Partial<FolioMessage> = {}): FolioMessage {
  return { id, tone: "info", text: id, createdAt, ...extra };
}

describe("groupMessages", () => {
  test("joins messages that come close together", () => {
    const groups = groupMessages([msg("a", 0), msg("b", 1_000), msg("c", 2_000)]);
    expect(groups.map((g) => g.items.map((m) => m.id))).toEqual([["a", "b", "c"]]);
    expect(groups[0].key).toBe("a");
  });

  test("starts a new group after a long pause", () => {
    const groups = groupMessages([msg("a", 0), msg("b", 31_000), msg("c", 32_000)], 30_000);
    expect(groups.map((g) => g.key)).toEqual(["a", "b"]);
    expect(groups[1].items.map((m) => m.id)).toEqual(["b", "c"]);
  });

  test("measures the gap from the previous message, not the group's first", () => {
    const groups = groupMessages([msg("a", 0), msg("b", 20_000), msg("c", 40_000)], 30_000);
    expect(groups).toHaveLength(1);
  });

  test("returns no groups for no messages", () => {
    expect(groupMessages([])).toEqual([]);
  });
});

describe("autoDismissDelay", () => {
  test("errors stay until dismissed", () => {
    expect(autoDismissDelay({ tone: "error" })).toBeNull();
  });

  test("messages with actions stay until dismissed", () => {
    expect(autoDismissDelay({ tone: "success", actions: [{ label: "Abrir", onSelect: () => {} }] })).toBeNull();
  });

  test("info and success leave on their own, success a bit later", () => {
    const info = autoDismissDelay({ tone: "info" });
    const success = autoDismissDelay({ tone: "success" });
    expect(info).toBeGreaterThan(0);
    expect(success).toBeGreaterThan(info ?? 0);
  });
});

test("expressionForTone maps every tone to a face", () => {
  expect(expressionForTone("error")).toBe("worried");
  expect(expressionForTone("celebrate")).toBe("celebrating");
  expect(expressionForTone("info")).toBe("happy");
});

test("unreadMessages keeps only messages not seen", () => {
  const messages = [msg("a", 0), msg("b", 1), msg("c", 2)];
  expect(unreadMessages(messages, new Set(["a"])).map((m) => m.id)).toEqual(["b", "c"]);
});
