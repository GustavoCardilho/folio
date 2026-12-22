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

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

/**
 * In-app navigation without a router: a desktop window has no address bar.
 * A view is either a tool id from the registry or one of the system pages.
 */
export type SystemView = "home" | "flows" | "agents" | "agents:triggers" | "integrations" | "settings";
export type ViewId = SystemView | `tool:${string}` | `flow:${string}`;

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

export interface NavigationGuardMessage {
  title: string;
  description: string;
  stayLabel?: string;
  leaveLabel?: string;
  /**
   * Work that is cheap to redo (a loaded file and its options): leaving does not
   * ask, but nothing outside the user's own clicks may replace the page.
   */
  quiet?: boolean;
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
  /** Register an active unsaved-changes guard; returns an unregister callback. */
  setGuard: (guard: NavigationGuardMessage | null) => void;
  /** Whether the current page holds work that leaving would lose. */
  hasUnsavedWork: () => boolean;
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
  const guardRef = useRef<NavigationGuardMessage | null>(null);
  const [pendingLeave, setPendingLeave] = useState<{
    message: NavigationGuardMessage;
    proceed: () => void;
  } | null>(null);

  const setGuard = useCallback((guard: NavigationGuardMessage | null) => {
    guardRef.current = guard;
  }, []);
  const hasUnsavedWork = useCallback(() => guardRef.current !== null, []);

  const commitNavigate = useCallback((view: ViewId) => {
    setState((prev) => {
      const next = transitionNavigate(prev, view);
      stateRef.current = next;
      return next;
    });
  }, []);

  const navigate = useCallback(
    (view: ViewId) => {
      if (guardRef.current && !guardRef.current.quiet && view !== stateRef.current.view) {
        setPendingLeave({
          message: guardRef.current,
          proceed: () => {
            guardRef.current = null;
            commitNavigate(view);
          },
        });
        return;
      }
      commitNavigate(view);
    },
    [commitNavigate],
  );

  const commitOpenTool = useCallback((id: string, files?: readonly string[]) => {
    seqRef.current += 1;
    const seq = seqRef.current;
    setState(() => {
      const next = transitionOpenTool(id, files, seq);
      stateRef.current = next;
      return next;
    });
  }, []);

  const openTool = useCallback(
    (id: string, files?: readonly string[]) => {
      const targetView = toolView(id);
      if (
        guardRef.current &&
        !guardRef.current.quiet &&
        targetView !== stateRef.current.view
      ) {
        setPendingLeave({
          message: guardRef.current,
          proceed: () => {
            guardRef.current = null;
            commitOpenTool(id, files);
          },
        });
        return;
      }
      commitOpenTool(id, files);
    },
    [commitOpenTool],
  );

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
      setGuard,
      hasUnsavedWork,
    }),
    [state.view, state.pendingFiles, navigate, openTool, consumeToolFiles, setGuard, hasUnsavedWork],
  );
  return (
    <NavigationContext.Provider value={value}>
      {children}
      <Dialog
        open={pendingLeave !== null}
        onOpenChange={(open) => {
          if (!open) setPendingLeave(null);
        }}
      >
        <DialogContent data-testid="unsaved-changes-dialog" showCloseButton={false}>
          <DialogHeader>
            <DialogTitle>{pendingLeave?.message.title}</DialogTitle>
            <DialogDescription>{pendingLeave?.message.description}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setPendingLeave(null)}>
              {pendingLeave?.message.stayLabel ?? "Continuar editando"}
            </Button>
            <Button
              type="button"
              variant="destructive"
              data-testid="unsaved-leave-confirm"
              onClick={() => {
                const action = pendingLeave?.proceed;
                setPendingLeave(null);
                action?.();
              }}
            >
              {pendingLeave?.message.leaveLabel ?? "Sair sem salvar"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </NavigationContext.Provider>
  );
}

/**
 * Ask the user before navigating away or closing the window when `when` is true.
 */
export function useNavigationGuard(when: boolean, message: NavigationGuardMessage): void {
  const { setGuard } = useNavigation();
  const title = message.title;
  const description = message.description;
  const stayLabel = message.stayLabel;
  const leaveLabel = message.leaveLabel;

  useEffect(() => {
    if (!when) {
      setGuard(null);
      return;
    }
    setGuard({ title, description, stayLabel, leaveLabel });
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => {
      setGuard(null);
      window.removeEventListener("beforeunload", onBeforeUnload);
    };
  }, [when, title, description, stayLabel, leaveLabel, setGuard]);
}

const QUIET_GUARD: NavigationGuardMessage = { title: "", description: "", quiet: true };

/**
 * Mark the page as holding work in progress, so live `show` events are offered
 * instead of replacing it. Unlike `useNavigationGuard`, leaving never asks.
 */
export function useWorkInProgress(when: boolean): void {
  const { setGuard } = useNavigation();
  useEffect(() => {
    if (!when) return;
    setGuard(QUIET_GUARD);
    return () => setGuard(null);
  }, [when, setGuard]);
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

/** The editor of one flow. */
export function flowView(id: string): ViewId {
  return `flow:${id}`;
}
