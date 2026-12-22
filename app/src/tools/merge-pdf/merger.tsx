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

import {
  cancelMerge,
  expandInputs,
  inspectPdfs,
  mergePdfs,
  onMergeProgress,
  openPdf,
  pickInputFolders,
  pickPdfFiles,
  pickSavePdfPath,
  revealFile,
} from "@/api";
import { useFolio } from "@/folio/folio";
import { copy, formatMergeError, parseMergeError } from "./copy";
import {
  appendSortedPaths,
  applyInspectResults,
  chunkArray,
  ensurePdfExtension,
  markPathProblem,
  moveRow,
  removeProblemRows,
  removeRow,
  reverseRows,
  sortRowsByName,
  suggestOutputPath,
  summarizeList,
  type InspectUpdate,
  type ListStats,
} from "./list";
import type { MergeProgress, MergeRow, PdfProblem } from "./types";

export const MERGE_TOOL_ID = "merge-pdf";

const INSPECT_CHUNK_SIZE = 100;

interface MergerValue {
  rows: MergeRow[];
  stats: ListStats;
  /** True while Rust is expanding dropped/picked folders off the UI thread. */
  isExpanding: boolean;
  /** True while a merge is actively running (locks the list). */
  isMerging: boolean;
  /** True after the user clicked Cancel and we are waiting for Rust to stop. */
  isCancelling: boolean;
  progress: MergeProgress | null;
  /** Bumped each time a merge completes, to replay the subtle celebration. */
  celebration: number;
  addPaths: (paths: string[]) => Promise<void>;
  addExpandedPdfs: (pdfs: string[], ignored: number) => void;
  chooseFiles: () => Promise<void>;
  chooseFolders: () => Promise<void>;
  move: (fromIndex: number, toIndex: number) => void;
  remove: (id: string) => void;
  removeProblems: () => number;
  sortByName: () => void;
  reverse: () => void;
  clear: () => void;
  startMerge: () => Promise<void>;
  cancel: () => Promise<void>;
}

const MergerContext = createContext<MergerValue | null>(null);

function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

let rowCounter = 0;
function nextRowId(): string {
  rowCounter += 1;
  return `merge-${Date.now()}-${rowCounter}`;
}

export function MergerProvider({ children }: { children: ReactNode }) {
  const { say } = useFolio();

  const [rows, setRows] = useState<MergeRow[]>([]);
  const [expandingCount, setExpandingCount] = useState(0);
  const [isMerging, setIsMerging] = useState(false);
  const [isCancelling, setIsCancelling] = useState(false);
  const [progress, setProgress] = useState<MergeProgress | null>(null);
  const [celebration, setCelebration] = useState(0);

  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const liveIdsRef = useRef<Set<string>>(new Set());
  const mergingRef = useRef(false);
  const cancellingRef = useRef(false);
  const pickingSaveRef = useRef(false);

  const stats = useMemo(() => summarizeList(rows), [rows]);

  // Listen to merge progress events from the Rust backend.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onMergeProgress((ev) => {
      if (!mergingRef.current) return;
      setProgress(ev);
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {
        // Outside Tauri (a plain browser) there are no events to listen to.
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const inspectAdded = useCallback(
    async (added: MergeRow[]) => {
      const chunks = chunkArray(added, INSPECT_CHUNK_SIZE);
      let reportedError = false;

      for (let c = 0; c < chunks.length; c += 1) {
        if (liveIdsRef.current.size === 0) break;

        // Skip rows removed or cleared before this chunk's IPC call starts.
        const active = chunks[c].filter((row) => liveIdsRef.current.has(row.id));
        if (active.length === 0) continue;

        try {
          const summaries = await inspectPdfs(active.map((row) => row.path));
          const updates: InspectUpdate[] = new Array(active.length);
          for (let i = 0; i < active.length; i += 1) {
            updates[i] = {
              id: active[i].id,
              summary: summaries[i] ?? {
                path: active[i].path,
                pages: null,
                bytes: 0,
                problem: "unreadable",
              },
            };
          }
          setRows((prev) => applyInspectResults(prev, updates));
        } catch (err) {
          const fallback: InspectUpdate[] = active.map((row) => ({
            id: row.id,
            summary: {
              path: row.path,
              pages: null,
              bytes: 0,
              problem: "unreadable",
            },
          }));
          setRows((prev) => applyInspectResults(prev, fallback));
          if (!reportedError) {
            reportedError = true;
            say({ tone: "error", text: copy.inspectError, detail: formatError(err) });
          }
        }
      }
    },
    [say],
  );

  const addExpandedPdfs = useCallback(
    (pdfs: string[], ignored: number) => {
      if (mergingRef.current) {
        say({ tone: "info", text: copy.busyDrop });
        return;
      }
      if (pdfs.length === 0) {
        say({ tone: "info", text: ignored > 0 ? copy.ignoredNonPdf(ignored) : copy.noPdf });
        return;
      }
      if (ignored > 0) {
        say({ tone: "info", text: copy.ignoredNonPdf(ignored) });
      }

      const { added } = appendSortedPaths([], pdfs, nextRowId);
      for (let i = 0; i < added.length; i += 1) {
        liveIdsRef.current.add(added[i].id);
      }
      setRows((prev) => (prev.length === 0 ? added : [...prev, ...added]));
      void inspectAdded(added);
    },
    [inspectAdded, say],
  );

  const addPaths = useCallback(
    async (rawPaths: string[]) => {
      if (rawPaths.length === 0) return;
      if (mergingRef.current) {
        say({ tone: "info", text: copy.busyDrop });
        return;
      }

      setExpandingCount((n) => n + 1);
      try {
        const expanded = await expandInputs(rawPaths);
        addExpandedPdfs(expanded.pdfs, expanded.ignored);
      } catch (err) {
        say({ tone: "error", text: copy.expandError, detail: formatError(err) });
      } finally {
        setExpandingCount((n) => Math.max(0, n - 1));
      }
    },
    [addExpandedPdfs, say],
  );

  const chooseFiles = useCallback(async () => {
    if (mergingRef.current) return;
    try {
      const paths = await pickPdfFiles();
      if (paths.length > 0) await addPaths(paths);
    } catch (err) {
      say({ tone: "error", text: copy.pickError, detail: formatError(err) });
    }
  }, [addPaths, say]);

  const chooseFolders = useCallback(async () => {
    if (mergingRef.current) return;
    try {
      const paths = await pickInputFolders();
      if (paths.length > 0) await addPaths(paths);
    } catch (err) {
      say({ tone: "error", text: copy.pickError, detail: formatError(err) });
    }
  }, [addPaths, say]);

  const move = useCallback((fromIndex: number, toIndex: number) => {
    if (mergingRef.current) return;
    setRows((prev) => moveRow(prev, fromIndex, toIndex));
  }, []);

  const remove = useCallback((id: string) => {
    if (mergingRef.current) return;
    liveIdsRef.current.delete(id);
    setRows((prev) => removeRow(prev, id));
  }, []);

  const removeProblems = useCallback((): number => {
    if (mergingRef.current) return 0;
    let removed = 0;
    setRows((prev) => {
      for (let i = 0; i < prev.length; i += 1) {
        if (prev[i].problem !== null) {
          liveIdsRef.current.delete(prev[i].id);
          removed += 1;
        }
      }
      return removeProblemRows(prev);
    });
    return removed;
  }, []);

  const sortByName = useCallback(() => {
    if (mergingRef.current) return;
    setRows((prev) => sortRowsByName(prev));
  }, []);

  const reverse = useCallback(() => {
    if (mergingRef.current) return;
    setRows((prev) => reverseRows(prev));
  }, []);

  const clear = useCallback(() => {
    if (mergingRef.current) return;
    liveIdsRef.current.clear();
    setRows([]);
  }, []);

  const handleOpenPdf = useCallback(
    async (path: string) => {
      try {
        await openPdf(path);
      } catch (err) {
        say({ tone: "error", text: copy.openPdfError, detail: formatError(err) });
      }
    },
    [say],
  );

  const handleRevealFile = useCallback(
    async (path: string) => {
      try {
        await revealFile(path);
      } catch (err) {
        say({ tone: "error", text: copy.revealFileError, detail: formatError(err) });
      }
    },
    [say],
  );

  const startMerge = useCallback(async () => {
    if (mergingRef.current || pickingSaveRef.current) return;
    const current = rowsRef.current;
    if (!summarizeList(current).canMerge) return;

    pickingSaveRef.current = true;
    let selected: string | null;
    try {
      selected = await pickSavePdfPath(suggestOutputPath(current[0].path));
    } catch (err) {
      say({ tone: "error", text: copy.saveDialogError, detail: formatError(err) });
      return;
    } finally {
      pickingSaveRef.current = false;
    }

    // Cancelling the save dialog is silent.
    if (!selected) return;

    const latest = rowsRef.current;
    if (!summarizeList(latest).canMerge) return;

    const output = ensurePdfExtension(selected);
    const inputs = latest.map((row) => row.path);

    mergingRef.current = true;
    cancellingRef.current = false;
    setIsMerging(true);
    setIsCancelling(false);
    setProgress(null);

    try {
      const report = await mergePdfs(inputs, output);
      setCelebration((n) => n + 1);
      say({
        tone: "celebrate",
        text: copy.mergeSuccess(report),
        actions: [
          { label: copy.openPdf, onSelect: () => void handleOpenPdf(report.output) },
          { label: copy.revealFile, onSelect: () => void handleRevealFile(report.output) },
        ],
      });
      if (report.signedInputs.length > 0) {
        const warning = copy.signedWarning(report.signedInputs);
        say({ tone: "warning", text: warning.text, detail: warning.detail });
      }
    } catch (err) {
      const parsed = parseMergeError(err);
      if (
        parsed.path &&
        (parsed.code === "missing" ||
          parsed.code === "encrypted" ||
          parsed.code === "unreadable")
      ) {
        const problem: PdfProblem = parsed.code;
        setRows((prev) => markPathProblem(prev, parsed.path!, problem));
      }
      const message = formatMergeError(parsed);
      say({ tone: message.tone, text: message.text, detail: message.detail });
    } finally {
      mergingRef.current = false;
      cancellingRef.current = false;
      setIsMerging(false);
      setIsCancelling(false);
      setProgress(null);
    }
  }, [handleOpenPdf, handleRevealFile, say]);

  const cancel = useCallback(async () => {
    if (!mergingRef.current || cancellingRef.current) return;
    cancellingRef.current = true;
    setIsCancelling(true);
    try {
      await cancelMerge();
    } catch (err) {
      cancellingRef.current = false;
      setIsCancelling(false);
      say({ tone: "error", text: copy.cancelError, detail: formatError(err) });
    }
  }, [say]);

  const isExpanding = expandingCount > 0;

  const value = useMemo<MergerValue>(
    () => ({
      rows,
      stats,
      isExpanding,
      isMerging,
      isCancelling,
      progress,
      celebration,
      addPaths,
      addExpandedPdfs,
      chooseFiles,
      chooseFolders,
      move,
      remove,
      removeProblems,
      sortByName,
      reverse,
      clear,
      startMerge,
      cancel,
    }),
    [
      rows,
      stats,
      isExpanding,
      isMerging,
      isCancelling,
      progress,
      celebration,
      addPaths,
      addExpandedPdfs,
      chooseFiles,
      chooseFolders,
      move,
      remove,
      removeProblems,
      sortByName,
      reverse,
      clear,
      startMerge,
      cancel,
    ],
  );

  return <MergerContext.Provider value={value}>{children}</MergerContext.Provider>;
}

export function useMerger(): MergerValue {
  const ctx = useContext(MergerContext);
  if (!ctx) throw new Error("useMerger must be used inside MergerProvider");
  return ctx;
}
