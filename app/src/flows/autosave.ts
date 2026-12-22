export type SaveState = "saved" | "pending" | "saving" | "failed";

export interface Autosaver<T> {
  /** Something changed: save it soon. */
  change(value: T): void;
  /** Save now what is still to be saved. `false` when it could not be. */
  flush(): Promise<boolean>;
  /** Forget unsaved work, when another version takes its place. */
  discard(): void;
  readonly state: SaveState;
}

/**
 * Saves the latest value a moment after it changes, one save at a time, so an
 * older version never lands over a newer one.
 */
export function createAutosaver<T>(
  save: (value: T) => Promise<void>,
  onState: (state: SaveState, error?: unknown) => void,
  delay = 700,
): Autosaver<T> {
  let state: SaveState = "saved";
  let next: { value: T } | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let running: Promise<boolean> | null = null;

  const set = (value: SaveState, error?: unknown) => {
    state = value;
    onState(value, error);
  };

  const run = async (): Promise<boolean> => {
    while (next) {
      const current = next;
      next = null;
      set("saving");
      try {
        await save(current.value);
      } catch (error) {
        // A newer version replaces this one; otherwise it still has to be saved.
        next ??= current;
        set("failed", error);
        return false;
      }
    }
    set("saved");
    return true;
  };

  const flush = async (): Promise<boolean> => {
    clearTimeout(timer);
    if (running) {
      const ok = await running;
      return next && ok ? flush() : ok;
    }
    if (!next) return true;
    running = run().finally(() => (running = null));
    return running;
  };

  return {
    change(value) {
      next = { value };
      clearTimeout(timer);
      timer = setTimeout(() => void flush(), delay);
      if (state !== "saving") set("pending");
    },
    flush,
    discard() {
      clearTimeout(timer);
      next = null;
      if (state !== "saving") set("saved");
    },
    get state() {
      return state;
    },
  };
}
