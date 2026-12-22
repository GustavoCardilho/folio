import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";

import { toolView, useNavigation } from "@/app/navigation";

export const READER_TOOL_ID = "markdown-reader";

/** Which note is open. Lives above the pages so any tool can send a note to the reader. */
interface ReaderValue {
  notePath: string | null;
  /** Open a note (absolute path) and show the reader. */
  openNote: (path: string) => void;
  closeNote: () => void;
  /** Return to the note a link was followed from, or null when there is none. */
  goBack: (() => void) | null;
}

/** Notes kept to go back to. */
const MAX_HISTORY = 50;

const ReaderContext = createContext<ReaderValue | null>(null);

export function ReaderProvider({ children }: { children: ReactNode }) {
  const { navigate } = useNavigation();
  const [history, setHistory] = useState<string[]>([]);
  const notePath = history.at(-1) ?? null;

  const openNote = useCallback(
    (path: string) => {
      setHistory((prev) => (prev.at(-1) === path ? prev : [...prev, path].slice(-MAX_HISTORY)));
      navigate(toolView(READER_TOOL_ID));
    },
    [navigate],
  );
  const closeNote = useCallback(() => setHistory([]), []);
  const pop = useCallback(() => setHistory((prev) => prev.slice(0, -1)), []);
  const goBack = history.length > 1 ? pop : null;

  const value = useMemo(
    () => ({ notePath, openNote, closeNote, goBack }),
    [notePath, openNote, closeNote, goBack],
  );
  return <ReaderContext.Provider value={value}>{children}</ReaderContext.Provider>;
}

export function useReader(): ReaderValue {
  const ctx = useContext(ReaderContext);
  if (!ctx) throw new Error("useReader must be used inside ReaderProvider");
  return ctx;
}
