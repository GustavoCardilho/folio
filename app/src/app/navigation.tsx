import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

/**
 * In-app navigation without a router: a desktop window has no address bar.
 * A view is either a tool id from the registry or one of the system pages.
 */
export type SystemView = "home" | "integrations" | "settings";
export type ViewId = SystemView | `tool:${string}`;

export interface PendingToolFiles {
  toolId: string;
  files: string[];
  /** Monotonic sequence so passing the same file again still triggers consumption. */
  seq: number;
}

export interface NavigationState {
  view: ViewId;
  pendingFiles: PendingToolFiles | null;
}

/** Pure state transitions for navigation and tool file handoffs. */
export function transitionNavigate(state: NavigationState, view: ViewId): NavigationState {
  const keepPending =
    state.pendingFiles !== null && view === toolView(state.pendingFiles.toolId);
  return {
    view,
    pendingFiles: keepPending ? state.pendingFiles : null,
  };
}

export function transitionOpenTool(
  id: string,
  files: readonly string[] | undefined,
  nextSeq: number,
): NavigationState {
  const clean = files ? files.filter((file) => file.length > 0) : [];
  return {
    view: toolView(id),
    pendingFiles: clean.length > 0 ? { toolId: id, files: clean, seq: nextSeq } : null,
  };
}

export function transitionConsumeToolFiles(
  state: NavigationState,
  toolId: string,
): { next: NavigationState; files: string[] | null } {
  if (!state.pendingFiles || state.pendingFiles.toolId !== toolId) {
    return { next: state, files: null };
  }
  return {
    next: { view: state.view, pendingFiles: null },
    files: state.pendingFiles.files,
  };
}

export interface NavigationValue {
  view: ViewId;
  navigate: (view: ViewId) => void;
  /** Open a tool and hand it files to load on arrival (used by split, protect, etc.). */
  openTool: (id: string, files?: readonly string[]) => void;
  /** Unconsumed files handed to a tool via `openTool`, if any. */
  pendingFiles: PendingToolFiles | null;
  /** Consume and clear pending files for `toolId`, returning them (or `null`). */
  consumeToolFiles: (toolId: string) => string[] | null;
}

const NavigationContext = createContext<NavigationValue | null>(null);

export function NavigationProvider({
  initial = "home",
  children,
}: {
  initial?: ViewId;
  children: ReactNode;
}) {
  const [state, setState] = useState<NavigationState>({ view: initial, pendingFiles: null });
  const stateRef = useRef(state);
  stateRef.current = state;
  const seqRef = useRef(0);

  const navigate = useCallback((view: ViewId) => {
    setState((prev) => {
      const next = transitionNavigate(prev, view);
      stateRef.current = next;
      return next;
    });
  }, []);

  const openTool = useCallback((id: string, files?: readonly string[]) => {
    seqRef.current += 1;
    const seq = seqRef.current;
    setState(() => {
      const next = transitionOpenTool(id, files, seq);
      stateRef.current = next;
      return next;
    });
  }, []);

  const consumeToolFiles = useCallback((toolId: string): string[] | null => {
    const { next, files } = transitionConsumeToolFiles(stateRef.current, toolId);
    if (!files) return null;
    stateRef.current = next;
    setState(next);
    return files;
  }, []);

  const value = useMemo<NavigationValue>(
    () => ({
      view: state.view,
      navigate,
      openTool,
      pendingFiles: state.pendingFiles,
      consumeToolFiles,
    }),
    [state.view, state.pendingFiles, navigate, openTool, consumeToolFiles],
  );
  return <NavigationContext.Provider value={value}>{children}</NavigationContext.Provider>;
}

export function useNavigation(): NavigationValue {
  const ctx = useContext(NavigationContext);
  if (!ctx) throw new Error("useNavigation must be used inside NavigationProvider");
  return ctx;
}

/**
 * Receive files handed to a tool via `openTool(id, files)`. Fires once per
 * handoff and clears the pending payload immediately.
 */
export function useIncomingFiles(
  toolId: string,
  onFiles: (files: string[]) => void,
): void {
  const { pendingFiles, consumeToolFiles } = useNavigation();
  const callbackRef = useRef(onFiles);
  callbackRef.current = onFiles;

  useEffect(() => {
    if (!pendingFiles || pendingFiles.toolId !== toolId) return;
    const files = consumeToolFiles(toolId);
    if (files && files.length > 0) callbackRef.current(files);
  }, [pendingFiles, consumeToolFiles, toolId]);
}

export function toolView(id: string): ViewId {
  return `tool:${id}`;
}
