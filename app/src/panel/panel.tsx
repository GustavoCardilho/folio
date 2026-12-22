import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";

import {
  resolveCloseDocument,
  resolveOpenDocument,
  resolveSetChatOpen,
  resolveSidebarToggle,
  resolveWorkspace,
  visiblePanels,
  type PanelDocument,
  type PanelOpenState,
  type SidebarChoice,
  type WorkspaceMode,
} from "./layout";

export type { PanelDocument };

/** Public side-panel contract (design section 1): what is on screen. */
export interface PanelValue {
  document: PanelDocument | null;
  chatOpen: boolean;
  /** The chat has no room for a document beside it: opening one would hide it. */
  chatAlone: boolean;
  openDocument(doc: PanelDocument): void;
  closeDocument(): void;
  setChatOpen(open: boolean): void;
}

interface PanelHostValue {
  mode: WorkspaceMode;
  contentWidth: number;
  sidebarOpen: boolean;
  setSidebarOpen: (open: boolean) => void;
}

const PanelContext = createContext<PanelValue | null>(null);
const PanelHostContext = createContext<PanelHostValue | null>(null);

function currentWidth(): number {
  return typeof window !== "undefined" && window.innerWidth > 0 ? window.innerWidth : 1280;
}

/**
 * Holds side-panel state (`document` and `chatOpen`) above navigation so open
 * panels survive page switches, and decides how they share the window. Widths
 * come from the window, not from measuring: collapsing the sidebar to make
 * room would otherwise change the very number that asked for it.
 */
export function PanelProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<PanelOpenState>({
    document: null,
    chatOpen: false,
    lastOpened: null,
  });
  const [windowWidth, setWindowWidth] = useState(currentWidth);
  const [sidebar, setSidebar] = useState<SidebarChoice>({ open: true, pinned: false });

  useEffect(() => {
    const onResize = () => setWindowWidth(currentWidth());
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const bothOpen = state.document !== null && state.chatOpen;
  useEffect(() => {
    if (!bothOpen) setSidebar((prev) => (prev.pinned ? { ...prev, pinned: false } : prev));
  }, [bothOpen]);

  const { mode, sidebarOpen, contentWidth } = resolveWorkspace(
    windowWidth,
    sidebar,
    state.document !== null,
    state.chatOpen,
  );
  const { document, chatOpen } = visiblePanels(state, mode);
  // Asked as if a document were open, to know before one is.
  const chatAlone =
    chatOpen && resolveWorkspace(windowWidth, sidebar, true, true).mode === "single";

  const openDocument = useCallback((doc: PanelDocument) => {
    setState((prev) => resolveOpenDocument(prev, doc));
  }, []);
  const closeDocument = useCallback(() => setState(resolveCloseDocument), []);
  const setChatOpen = useCallback((open: boolean) => {
    setState((prev) => resolveSetChatOpen(prev, open));
  }, []);
  const setSidebarOpen = useCallback(
    (open: boolean) => setSidebar(resolveSidebarToggle(open, bothOpen)),
    [bothOpen],
  );

  const value = useMemo<PanelValue>(
    () => ({ document, chatOpen, chatAlone, openDocument, closeDocument, setChatOpen }),
    [document, chatOpen, chatAlone, openDocument, closeDocument, setChatOpen],
  );
  const hostValue = useMemo<PanelHostValue>(
    () => ({ mode, contentWidth, sidebarOpen, setSidebarOpen }),
    [mode, contentWidth, sidebarOpen, setSidebarOpen],
  );

  return (
    <PanelHostContext.Provider value={hostValue}>
      <PanelContext.Provider value={value}>{children}</PanelContext.Provider>
    </PanelHostContext.Provider>
  );
}

export function usePanel(): PanelValue {
  const ctx = useContext(PanelContext);
  if (!ctx) throw new Error("usePanel must be used inside PanelProvider");
  return ctx;
}

/** Internal hook for the shell: how the columns and the sidebar share the window. */
export function usePanelHost(): PanelHostValue {
  const ctx = useContext(PanelHostContext);
  if (!ctx) throw new Error("usePanelHost must be used inside PanelProvider");
  return ctx;
}
