import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";

import { toolView, useNavigation } from "@/app/navigation";

export const READER_TOOL_ID = "markdown-reader";

/** Which note is open. Lives above the pages so any tool can send a note to the reader. */
interface ReaderValue {
  notePath: string | null;
  /** Open a note (absolute path) and show the reader. */
  openNote: (path: string) => void;
  closeNote: () => void;
}

const ReaderContext = createContext<ReaderValue | null>(null);

export function ReaderProvider({ children }: { children: ReactNode }) {
  const { navigate } = useNavigation();
  const [notePath, setNotePath] = useState<string | null>(null);

  const openNote = useCallback(
    (path: string) => {
      setNotePath(path);
      navigate(toolView(READER_TOOL_ID));
    },
    [navigate],
  );
  const closeNote = useCallback(() => setNotePath(null), []);

  const value = useMemo(() => ({ notePath, openNote, closeNote }), [notePath, openNote, closeNote]);
  return <ReaderContext.Provider value={value}>{children}</ReaderContext.Provider>;
}

export function useReader(): ReaderValue {
  const ctx = useContext(ReaderContext);
  if (!ctx) throw new Error("useReader must be used inside ReaderProvider");
  return ctx;
}
