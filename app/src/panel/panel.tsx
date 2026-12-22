import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import {
  resolveOpenDocument,
  resolveSetChatOpen,
  resolveWidthShrink,
  type PanelDocument,
  type PanelOpenState,
} from "./layout";

export type { PanelDocument };

/** Public side-panel contract (design section 1). */
export interface PanelValue {
  document: PanelDocument | null;
  chatOpen: boolean;
  openDocument(doc: PanelDocument): void;
  closeDocument(): void;
  setChatOpen(open: boolean): void;
}

interface PanelHostValue {
  containerWidth: number;
  setContainerWidth: (width: number) => void;
}

const PanelContext = createContext<PanelValue | null>(null);
const PanelHostContext = createContext<PanelHostValue | null>(null);

function initialWidth(): number {
  return typeof window !== "undefined" && window.innerWidth > 0 ? window.innerWidth : 1280;
}

/**
 * Holds side-panel state (`document` and `chatOpen`) above navigation so open
 * panels survive page switches and obey the 420px minimum page-width rule.
 */
export function PanelProvider({ children }: { children: ReactNode }) {
  const [state, setState] = useState<PanelOpenState>({
    document: null,
    chatOpen: false,
    lastOpened: null,
  });
  const [containerWidth, setContainerWidthState] = useState<number>(initialWidth);
  const widthRef = useRef<number>(containerWidth);
  widthRef.current = containerWidth;

  const setContainerWidth = useCallback((width: number) => {
    if (!Number.isFinite(width) || width <= 0) return;
    const rounded = Math.round(width);
    if (rounded === widthRef.current) return;
    widthRef.current = rounded;
    setContainerWidthState(rounded);
    setState((prev) => resolveWidthShrink(prev, rounded));
  }, []);

  const openDocument = useCallback((doc: PanelDocument) => {
    setState((prev) => resolveOpenDocument(prev, doc, widthRef.current));
  }, []);

  const closeDocument = useCallback(() => {
    setState((prev) =>
      prev.document === null
        ? prev
        : {
            document: null,
            chatOpen: prev.chatOpen,
            lastOpened: prev.chatOpen ? "chat" : null,
          },
    );
  }, []);

  const setChatOpen = useCallback((open: boolean) => {
    setState((prev) => resolveSetChatOpen(prev, open, widthRef.current));
  }, []);

  const value = useMemo<PanelValue>(
    () => ({
      document: state.document,
      chatOpen: state.chatOpen,
      openDocument,
      closeDocument,
      setChatOpen,
    }),
    [state.document, state.chatOpen, openDocument, closeDocument, setChatOpen],
  );

  const hostValue = useMemo<PanelHostValue>(
    () => ({ containerWidth, setContainerWidth }),
    [containerWidth, setContainerWidth],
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

/** Internal hook used by `SidePanel` to report its measured width. */
export function usePanelHost(): PanelHostValue {
  const ctx = useContext(PanelHostContext);
  if (!ctx) throw new Error("usePanelHost must be used inside PanelProvider");
  return ctx;
}
