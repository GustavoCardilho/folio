/** Undo and redo over whole values. Small edits to one field count as one. */
export interface History<T> {
  past: T[];
  present: T;
  future: T[];
  /** What the last edit was about, so typing does not fill the history. */
  tag: string | null;
  at: number;
}

export const MAX_UNDO = 100;
export const COALESCE_MS = 1_000;

export function startHistory<T>(present: T): History<T> {
  return { past: [], present, future: [], tag: null, at: 0 };
}

export function record<T>(history: History<T>, next: T, tag: string | null = null, now = Date.now()): History<T> {
  if (next === history.present) return history;
  const joins = tag !== null && tag === history.tag && now - history.at < COALESCE_MS && history.past.length > 0;
  return {
    past: joins ? history.past : [...history.past, history.present].slice(-MAX_UNDO),
    present: next,
    future: [],
    tag,
    at: now,
  };
}

export function undo<T>(history: History<T>): History<T> {
  const previous = history.past.at(-1);
  if (previous === undefined) return history;
  return {
    past: history.past.slice(0, -1),
    present: previous,
    future: [history.present, ...history.future],
    tag: null,
    at: 0,
  };
}

export function redo<T>(history: History<T>): History<T> {
  const [next, ...future] = history.future;
  if (next === undefined) return history;
  return { past: [...history.past, history.present], present: next, future, tag: null, at: 0 };
}

/** Change something that is not an edit, such as on/off, in every version. */
export function rewrite<T>(history: History<T>, change: (value: T) => T): History<T> {
  return {
    ...history,
    past: history.past.map(change),
    present: change(history.present),
    future: history.future.map(change),
  };
}
