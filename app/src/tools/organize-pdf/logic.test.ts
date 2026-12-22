import { describe, expect, test } from "bun:test";

import {
  createHistory,
  createInitialItems,
  deleteSelected,
  duplicateSelected,
  isOrganizeDirty,
  moveSelectedBy,
  pushHistory,
  redoHistory,
  reorderSelected,
  rotateSelected,
  toPageEdits,
  undoHistory,
} from "./logic";

describe("organize-pdf pure state and history", () => {
  test("reorders single and multi-selected pages cleanly", () => {
    const items = createInitialItems(5);
    // Move single page 1 to after page 3 (slot 3)
    const movedOne = reorderSelected(items, new Set(["orig-1"]), 3);
    expect(movedOne.map((i) => i.source)).toEqual([2, 3, 1, 4, 5]);

    // Move multiple non-contiguous pages (2 and 4) to the front (slot 0)
    const movedMulti = reorderSelected(items, new Set(["orig-2", "orig-4"]), 0);
    expect(movedMulti.map((i) => i.source)).toEqual([2, 4, 1, 3, 5]);

    // Move via keyboard delta
    const shiftedRight = moveSelectedBy(items, new Set(["orig-2", "orig-3"]), 1);
    expect(shiftedRight.map((i) => i.source)).toEqual([1, 4, 2, 3, 5]);
    const shiftedLeft = moveSelectedBy(shiftedRight, new Set(["orig-2", "orig-3"]), -1);
    expect(shiftedLeft.map((i) => i.source)).toEqual([1, 2, 3, 4, 5]);
  });

  test("duplicates, rotates, deletes (refusing empty result) and converts to PageEdit[]", () => {
    const items = createInitialItems(3);
    let seq = 1;
    const dup = duplicateSelected(items, new Set(["orig-2"]), () => `dup-${seq++}`);
    expect(dup.items.map((i) => i.source)).toEqual([1, 2, 2, 3]);
    expect(dup.createdUids).toEqual(["dup-1"]);

    const rotated = rotateSelected(dup.items, new Set(["dup-1"]), 90);
    expect(rotated[2].turn).toBe(90);
    expect(rotated[1].turn).toBe(0);

    const afterDelete = deleteSelected(rotated, new Set(["orig-1"]));
    expect(afterDelete?.map((i) => i.source)).toEqual([2, 2, 3]);

    // Refuses deleting every remaining page
    const allUids = new Set(afterDelete!.map((i) => i.uid));
    expect(deleteSelected(afterDelete!, allUids)).toBeNull();

    expect(toPageEdits(afterDelete!)).toEqual([
      { source: 2, turn: null },
      { source: 2, turn: "right" },
      { source: 3, turn: null },
    ]);
  });

  test("tracks undo/redo history and dirty state accurately", () => {
    let h = createHistory(4);
    expect(isOrganizeDirty(h.present, 4)).toBe(false);

    const rotated = rotateSelected(h.present, new Set(["orig-1"]), 90);
    h = pushHistory(h, rotated);
    expect(isOrganizeDirty(h.present, 4)).toBe(true);

    h = undoHistory(h);
    expect(isOrganizeDirty(h.present, 4)).toBe(false);

    h = redoHistory(h);
    expect(h.present[0].turn).toBe(90);
  });

  test("handles 500 pages in linear time", () => {
    const start = performance.now();
    const items = createInitialItems(500);
    const moved = reorderSelected(items, new Set(["orig-10", "orig-250", "orig-499"]), 200);
    const rotated = rotateSelected(moved, new Set(["orig-10", "orig-250"]), 180);
    const edits = toPageEdits(rotated);
    const elapsed = performance.now() - start;

    expect(edits.length).toBe(500);
    expect(elapsed).toBeLessThan(100);
  });
});
