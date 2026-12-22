import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

interface UnsavedWorkContextValue {
  hasUnsavedWork: boolean;
  setDirty: (id: string, dirty: boolean) => void;
}

const UnsavedWorkContext = createContext<UnsavedWorkContextValue | null>(null);

/**
 * Tracks whether the currently visible page holds unsaved work (staged files,
 * form choices, or a running local job) so live `open`/`show` events offer an
 * action instead of discarding the user's progress.
 */
export function UnsavedWorkProvider({ children }: { children: ReactNode }) {
  const dirtySetRef = useRef<Set<string>>(new Set());
  const [dirtyCount, setDirtyCount] = useState(0);

  const setDirty = useCallback((id: string, dirty: boolean) => {
    const set = dirtySetRef.current;
    const had = set.has(id);
    if (dirty && !had) {
      set.add(id);
      setDirtyCount(set.size);
    } else if (!dirty && had) {
      set.delete(id);
      setDirtyCount(set.size);
    }
  }, []);

  const value = useMemo<UnsavedWorkContextValue>(
    () => ({ hasUnsavedWork: dirtyCount > 0, setDirty }),
    [dirtyCount, setDirty],
  );

  return <UnsavedWorkContext.Provider value={value}>{children}</UnsavedWorkContext.Provider>;
}

/** Register whether the current component has unsaved work that must not be discarded. */
export function useUnsavedWork(dirty: boolean): void {
  const ctx = useContext(UnsavedWorkContext);
  const id = useId();
  useEffect(() => {
    if (!ctx) return;
    ctx.setDirty(id, dirty);
    return () => ctx.setDirty(id, false);
  }, [ctx, dirty, id]);
}

export function useHasUnsavedWork(): boolean {
  const ctx = useContext(UnsavedWorkContext);
  return ctx?.hasUnsavedWork ?? false;
}
