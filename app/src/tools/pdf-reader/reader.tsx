import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";

import { inspectPdf } from "@/api";
import { toolView, useNavigation } from "@/app/navigation";
import {
  loadRecentPdfs,
  recordRecentPdf,
  removeRecentPdf,
  saveRecentPdfs,
  type RecentPdf,
} from "./logic";

export const PDF_READER_TOOL_ID = "pdf-reader";

export interface ActivePdfTarget {
  path: string;
  page?: number;
  seq: number;
}

interface PdfReaderContextValue {
  active: ActivePdfTarget | null;
  recents: RecentPdf[];
  /** Open a PDF in the full-page PDF reader, optionally jumping to a 1-based page. */
  openPdfInReader: (path: string, page?: number) => void;
  /** Set the active PDF without forcing navigation (used when arriving via `openTool`). */
  setActivePdf: (path: string, page?: number) => void;
  closePdf: () => void;
  rememberPdf: (path: string, pages: number) => void;
  /** Inspect a PDF produced externally and record it in recents. */
  refreshRecentFromPath: (path: string) => void;
  removeRecent: (path: string) => void;
  clearRecents: () => void;
}

const PdfReaderContext = createContext<PdfReaderContextValue | null>(null);

export function PdfReaderProvider({ children }: { children: ReactNode }) {
  const { navigate } = useNavigation();
  const [active, setActive] = useState<ActivePdfTarget | null>(null);
  const [recents, setRecents] = useState<RecentPdf[]>(loadRecentPdfs);
  const seqRef = useRef(0);

  const setActivePdf = useCallback((path: string, page?: number) => {
    seqRef.current += 1;
    setActive({ path, page, seq: seqRef.current });
  }, []);

  const openPdfInReader = useCallback(
    (path: string, page?: number) => {
      setActivePdf(path, page);
      navigate(toolView(PDF_READER_TOOL_ID));
    },
    [navigate, setActivePdf],
  );

  const closePdf = useCallback(() => {
    setActive(null);
  }, []);

  const rememberPdf = useCallback((path: string, pages: number) => {
    setRecents((prev) => {
      const next = recordRecentPdf(prev, path, pages);
      saveRecentPdfs(next);
      return next;
    });
  }, []);

  const refreshRecentFromPath = useCallback(
    (path: string) => {
      void inspectPdf(path, null)
        .then((summary) => {
          rememberPdf(path, summary.pages ?? 0);
        })
        .catch(() => {
          rememberPdf(path, 0);
        });
    },
    [rememberPdf],
  );

  const removeRecent = useCallback((path: string) => {
    setRecents((prev) => {
      const next = removeRecentPdf(prev, path);
      saveRecentPdfs(next);
      return next;
    });
  }, []);

  const clearRecents = useCallback(() => {
    setRecents([]);
    saveRecentPdfs([]);
  }, []);

  const value = useMemo<PdfReaderContextValue>(
    () => ({
      active,
      recents,
      openPdfInReader,
      setActivePdf,
      closePdf,
      rememberPdf,
      refreshRecentFromPath,
      removeRecent,
      clearRecents,
    }),
    [
      active,
      recents,
      openPdfInReader,
      setActivePdf,
      closePdf,
      rememberPdf,
      refreshRecentFromPath,
      removeRecent,
      clearRecents,
    ],
  );

  return <PdfReaderContext.Provider value={value}>{children}</PdfReaderContext.Provider>;
}

export function usePdfReader(): PdfReaderContextValue {
  const ctx = useContext(PdfReaderContext);
  if (!ctx) throw new Error("usePdfReader must be used inside PdfReaderProvider");
  return ctx;
}
