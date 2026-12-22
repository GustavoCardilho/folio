import type { PageEdit, Turn } from "@/tools/pdf-tool/types";

export type RotationDegrees = 0 | 90 | 180 | 270;

export interface OrganizeItem {
  /** Stable React/selection key (distinct even across duplicates of the same source page). */
  uid: string;
  /** 1-based page number from the original PDF. */
  source: number;
  /** Relative clockwise rotation added in this session. */
  turn: RotationDegrees;
}

export interface OrganizeHistory {
  past: OrganizeItem[][];
  present: OrganizeItem[];
  future: OrganizeItem[][];
}

export const MAX_ORGANIZE_HISTORY = 50;

export function createInitialItems(pageCount: number): OrganizeItem[] {
  const count = Math.max(0, Math.floor(pageCount));
  const items = new Array<OrganizeItem>(count);
  for (let i = 0; i < count; i += 1) {
    items[i] = { uid: `orig-${i + 1}`, source: i + 1, turn: 0 };
  }
  return items;
}

export function createHistory(pageCount: number): OrganizeHistory {
  return {
    past: [],
    present: createInitialItems(pageCount),
    future: [],
  };
}

export function pushHistory(history: OrganizeHistory, next: OrganizeItem[]): OrganizeHistory {
  if (next === history.present) return history;
  const past =
    history.past.length >= MAX_ORGANIZE_HISTORY
      ? [...history.past.slice(history.past.length - MAX_ORGANIZE_HISTORY + 1), history.present]
      : [...history.past, history.present];
  return { past, present: next, future: [] };
}

export function undoHistory(history: OrganizeHistory): OrganizeHistory {
  if (history.past.length === 0) return history;
  const previous = history.past[history.past.length - 1];
  return {
    past: history.past.slice(0, -1),
    present: previous,
    future: [history.present, ...history.future],
  };
}

export function redoHistory(history: OrganizeHistory): OrganizeHistory {
  if (history.future.length === 0) return history;
  const next = history.future[0];
  return {
    past: [...history.past, history.present],
    present: next,
    future: history.future.slice(1),
  };
}

export function turnDegrees(current: RotationDegrees, delta: 90 | -90 | 180): RotationDegrees {
  const normalized = (((current + delta) % 360) + 360) % 360;
  return normalized as RotationDegrees;
}

export function degreesToTurn(degrees: RotationDegrees): Turn | null {
  if (degrees === 90) return "right";
  if (degrees === 180) return "half";
  if (degrees === 270) return "left";
  return null;
}

/** True when page count, order, or any page rotation differs from the original PDF. */
export function isOrganizeDirty(
  items: readonly OrganizeItem[],
  originalPageCount: number,
): boolean {
  if (items.length !== originalPageCount) return true;
  for (let i = 0; i < items.length; i += 1) {
    if (items[i].source !== i + 1 || items[i].turn !== 0) return true;
  }
  return false;
}

/**
 * Move one or several selected items together so the block lands at `targetSlot`
 * (`0..=items.length`, where `0` is before the first item and `items.length` is
 * after the last item in the pre-move list). Preserves relative order of moved
 * items and returns the same reference if nothing changed.
 */
export function reorderSelected(
  items: readonly OrganizeItem[],
  selectedUids: ReadonlySet<string>,
  targetSlot: number,
): OrganizeItem[] {
  if (items.length < 2 || selectedUids.size === 0) return items as OrganizeItem[];

  const clampedSlot = Math.max(0, Math.min(items.length, targetSlot));
  const moved: OrganizeItem[] = [];
  const remaining: OrganizeItem[] = [];
  let insertAt = 0;

  for (let i = 0; i < items.length; i += 1) {
    const item = items[i];
    if (selectedUids.has(item.uid)) {
      moved.push(item);
    } else {
      if (i < clampedSlot) insertAt += 1;
      remaining.push(item);
    }
  }

  if (moved.length === 0 || moved.length === items.length) return items as OrganizeItem[];

  const next = [
    ...remaining.slice(0, insertAt),
    ...moved,
    ...remaining.slice(insertAt),
  ];

  let changed = false;
  for (let i = 0; i < items.length; i += 1) {
    if (next[i].uid !== items[i].uid) {
      changed = true;
      break;
    }
  }
  return changed ? next : (items as OrganizeItem[]);
}

/** Shift the selected item(s) by `delta` positions (for keyboard Alt+Arrow / grab mode). */
export function moveSelectedBy(
  items: readonly OrganizeItem[],
  selectedUids: ReadonlySet<string>,
  delta: number,
): OrganizeItem[] {
  if (delta === 0 || items.length < 2 || selectedUids.size === 0) return items as OrganizeItem[];
  let firstIdx = -1;
  let lastIdx = -1;
  for (let i = 0; i < items.length; i += 1) {
    if (selectedUids.has(items[i].uid)) {
      if (firstIdx === -1) firstIdx = i;
      lastIdx = i;
    }
  }
  if (firstIdx === -1) return items as OrganizeItem[];

  const targetSlot =
    delta < 0
      ? Math.max(0, firstIdx + delta)
      : Math.min(items.length, lastIdx + 1 + delta);
  return reorderSelected(items, selectedUids, targetSlot);
}

/** Remove all selected pages. Returns `null` if that would leave the PDF empty. */
export function deleteSelected(
  items: readonly OrganizeItem[],
  selectedUids: ReadonlySet<string>,
): OrganizeItem[] | null {
  if (selectedUids.size === 0) return items as OrganizeItem[];
  const remaining = items.filter((item) => !selectedUids.has(item.uid));
  if (remaining.length === 0) return null;
  if (remaining.length === items.length) return items as OrganizeItem[];
  return remaining;
}

/** Duplicate every selected page right after itself, returning the new list and created UIDs. */
export function duplicateSelected(
  items: readonly OrganizeItem[],
  selectedUids: ReadonlySet<string>,
  nextUid: () => string,
): { items: OrganizeItem[]; createdUids: string[] } {
  if (selectedUids.size === 0) return { items: items as OrganizeItem[], createdUids: [] };
  const next: OrganizeItem[] = [];
  const createdUids: string[] = [];
  for (let i = 0; i < items.length; i += 1) {
    const item = items[i];
    next.push(item);
    if (selectedUids.has(item.uid)) {
      const uid = nextUid();
      createdUids.push(uid);
      next.push({ uid, source: item.source, turn: item.turn });
    }
  }
  return createdUids.length > 0 ? { items: next, createdUids } : { items: items as OrganizeItem[], createdUids: [] };
}

/** Rotate all selected pages by `delta` degrees. */
export function rotateSelected(
  items: readonly OrganizeItem[],
  selectedUids: ReadonlySet<string>,
  delta: 90 | -90 | 180,
): OrganizeItem[] {
  if (selectedUids.size === 0) return items as OrganizeItem[];
  let changed = false;
  const next = items.map((item) => {
    if (!selectedUids.has(item.uid)) return item;
    changed = true;
    return { ...item, turn: turnDegrees(item.turn, delta) };
  });
  return changed ? next : (items as OrganizeItem[]);
}

/** Convert UI organize items into the Rust `PageEdit[]` payload. */
export function toPageEdits(items: readonly OrganizeItem[]): PageEdit[] {
  return items.map((item) => ({
    source: item.source,
    turn: degreesToTurn(item.turn),
  }));
}
