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
  pickInputFolders,
  pickPdfFiles,
  pickSavePdfPath,
  revealFile,
} from "@/api";
import { toolView, useNavigation } from "@/app/navigation";
import { useFolio } from "@/folio/folio";
import { usePanel } from "@/panel/panel";
import { copy, formatMergeError, parseMergeError } from "./copy";
import {
  appendSortedPaths,
  applyInspectResults,
  chunkArray,
  markPathProblem,
  moveRow,
  removeRow,
  removeRowsByIds,
  resolveSavePdfPath,
  reverseRows,
  sortRowsByName,
  suggestOutputPath,
  summarizeList,
  type InspectUpdate,
  type ListStats,
} from "./list";
import type { MergeProgress, MergeReport, MergeRow, PdfProblem } from "./types";

export const MERGE_TOOL_ID = "merge-pdf";

const INSPECT_CHUNK_SIZE = 100;

interface PendingAddition {
  pdfs: string[];
  ignored: number;
}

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
  /** Result of the latest completed merge, shown as a SuccessCard until cleared. */
  lastResult: MergeReport | null;
  /** True only when focus stayed on the start button through the merge. */
  shouldFocusResult: boolean;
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
  resetForNewMerge: () => void;
  revealOutput: (path: string) => Promise<void>;
  markFocusLeftStartButton: () => void;
  startMerge: (options?: { startedFromButton?: boolean }) => Promise<void>;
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
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();
  const { view } = useNavigation();
  const viewRef = useRef(view);
  viewRef.current = view;

  const [rows, setRows] = useState<MergeRow[]>([]);
  const [isExpanding, setIsExpanding] = useState(false);
  const [isMerging, setIsMerging] = useState(false);
  const [isCancelling, setIsCancelling] = useState(false);
  const [progress, setProgress] = useState<MergeProgress | null>(null);
  const [lastResult, setLastResult] = useState<MergeReport | null>(null);
  const [shouldFocusResult, setShouldFocusResult] = useState(false);
  const [celebration, setCelebration] = useState(0);

  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const lastResultRef = useRef(lastResult);
  lastResultRef.current = lastResult;
  const liveIdsRef = useRef<Set<string>>(new Set());
  const activeExpansionsRef = useRef<Set<number>>(new Set());
  const expandTokenRef = useRef(0);
  const clearGenRef = useRef(0);
  const pendingAdditionsRef = useRef<PendingAddition[]>([]);
  const mergingRef = useRef(false);
  const cancellingRef = useRef(false);
  const pickingSaveRef = useRef(false);
  const startedFromButtonRef = useRef(false);

  const stats = useMemo(() => summarizeList(rows, isExpanding), [rows, isExpanding]);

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

  const appendNow = useCallback(
    (pdfs: string[], ignored: number) => {
      if (pdfs.length === 0) {
        say({ tone: "info", text: ignored > 0 ? copy.ignoredNonPdf(ignored) : copy.noPdf });
        return;
      }
      if (ignored > 0) {
        say({ tone: "info", text: copy.ignoredNonPdf(ignored) });
      }

      const { added } = appendSortedPaths([], pdfs, nextRowId);
      const replacingResult = lastResultRef.current !== null;
      if (replacingResult) {
        liveIdsRef.current.clear();
        setLastResult(null);
        setShouldFocusResult(false);
      }
      for (let i = 0; i < added.length; i += 1) {
        liveIdsRef.current.add(added[i].id);
      }
      setRows((prev) => (replacingResult || prev.length === 0 ? added : [...prev, ...added]));
      void inspectAdded(added);
    },
    [inspectAdded, say],
  );

  const flushPendingAdditions = useCallback(() => {
    if (mergingRef.current || pickingSaveRef.current) return;
    const queued = pendingAdditionsRef.current;
    if (queued.length === 0) return;
    pendingAdditionsRef.current = [];
    for (let i = 0; i < queued.length; i += 1) {
      appendNow(queued[i].pdfs, queued[i].ignored);
    }
  }, [appendNow]);

  const addExpandedPdfs = useCallback(
    (pdfs: string[], ignored: number) => {
      if (pdfs.length === 0) {
        say({ tone: "info", text: ignored > 0 ? copy.ignoredNonPdf(ignored) : copy.noPdf });
        return;
      }
      if (mergingRef.current || pickingSaveRef.current) {
        pendingAdditionsRef.current.push({ pdfs, ignored });
        say({ tone: "info", text: copy.queuedWhileMerging(pdfs.length) });
        return;
      }
      appendNow(pdfs, ignored);
    },
    [appendNow, say],
  );

  const addPaths = useCallback(
    async (rawPaths: string[]) => {
      if (rawPaths.length === 0) return;

      const gen = clearGenRef.current;
      const token = ++expandTokenRef.current;
      activeExpansionsRef.current.add(token);
      setIsExpanding(true);

      try {
        const expanded = await expandInputs(rawPaths);
        activeExpansionsRef.current.delete(token);
        setIsExpanding(activeExpansionsRef.current.size > 0);
        if (gen !== clearGenRef.current) return;
        addExpandedPdfs(expanded.pdfs, expanded.ignored);
      } catch (err) {
        activeExpansionsRef.current.delete(token);
        setIsExpanding(activeExpansionsRef.current.size > 0);
        if (gen !== clearGenRef.current) return;
        say({ tone: "error", text: copy.expandError, detail: formatError(err) });
      }
    },
    [addExpandedPdfs, say],
  );

  const chooseFiles = useCallback(async () => {
    if (mergingRef.current || pickingSaveRef.current) return;
    try {
      const paths = await pickPdfFiles();
      if (paths.length > 0) await addPaths(paths);
    } catch (err) {
      say({ tone: "error", text: copy.pickError, detail: formatError(err) });
    }
  }, [addPaths, say]);

  const chooseFolders = useCallback(async () => {
    if (mergingRef.current || pickingSaveRef.current) return;
    try {
      const paths = await pickInputFolders();
      if (paths.length > 0) await addPaths(paths);
    } catch (err) {
      say({ tone: "error", text: copy.pickError, detail: formatError(err) });
    }
  }, [addPaths, say]);

  const move = useCallback((fromIndex: number, toIndex: number) => {
    if (mergingRef.current || pickingSaveRef.current) return;
    setRows((prev) => moveRow(prev, fromIndex, toIndex));
  }, []);

  const remove = useCallback((id: string) => {
    if (mergingRef.current || pickingSaveRef.current) return;
    liveIdsRef.current.delete(id);
    setRows((prev) => removeRow(prev, id));
  }, []);

  const removeProblems = useCallback((): number => {
    if (mergingRef.current || pickingSaveRef.current) return 0;
    const problemIds = new Set<string>();
    const current = rowsRef.current;
    for (let i = 0; i < current.length; i += 1) {
      if (current[i].problem !== null) {
        problemIds.add(current[i].id);
        liveIdsRef.current.delete(current[i].id);
      }
    }
    if (problemIds.size === 0) return 0;
    setRows((prev) => removeRowsByIds(prev, problemIds));
    return problemIds.size;
  }, []);

  const sortByName = useCallback(() => {
    if (mergingRef.current || pickingSaveRef.current) return;
    setRows((prev) => sortRowsByName(prev));
  }, []);

  const reverse = useCallback(() => {
    if (mergingRef.current || pickingSaveRef.current) return;
    setRows((prev) => reverseRows(prev));
  }, []);

  const clear = useCallback(() => {
    if (mergingRef.current || pickingSaveRef.current) return;
    clearGenRef.current += 1;
    activeExpansionsRef.current.clear();
    pendingAdditionsRef.current = [];
    liveIdsRef.current.clear();
    setIsExpanding(false);
    setLastResult(null);
    setShouldFocusResult(false);
    setRows([]);
  }, []);

  const resetForNewMerge = useCallback(() => {
    clear();
  }, [clear]);

  const markFocusLeftStartButton = useCallback(() => {
    startedFromButtonRef.current = false;
  }, []);

  const revealOutput = useCallback(
    async (path: string) => {
      try {
        await revealFile(path);
      } catch (err) {
        say({ tone: "error", text: copy.revealFileError, detail: formatError(err) });
      }
    },
    [say],
  );

  const startMerge = useCallback(async (options?: { startedFromButton?: boolean }) => {
    if (
      mergingRef.current ||
      pickingSaveRef.current ||
      activeExpansionsRef.current.size > 0
    ) {
      return;
    }

    // Snapshot the exact list the user saw when clicking Mesclar.
    const snapshot = rowsRef.current;
    if (!summarizeList(snapshot, false).canMerge) return;
    const inputs = snapshot.map((row) => row.path);
    const initialDefaultPath = suggestOutputPath(snapshot[0].path);

    startedFromButtonRef.current = Boolean(options?.startedFromButton);
    pickingSaveRef.current = true;
    let output: string | null;
    try {
      output = await resolveSavePdfPath(initialDefaultPath, pickSavePdfPath);
    } catch (err) {
      pickingSaveRef.current = false;
      startedFromButtonRef.current = false;
      say({ tone: "error", text: copy.saveDialogError, detail: formatError(err) });
      flushPendingAdditions();
      return;
    }

    // Cancelling the save dialog is silent.
    if (!output) {
      pickingSaveRef.current = false;
      startedFromButtonRef.current = false;
      flushPendingAdditions();
      return;
    }

    mergingRef.current = true;
    pickingSaveRef.current = false;
    cancellingRef.current = false;
    setIsMerging(true);
    setIsCancelling(false);
    setProgress(null);

    try {
      const report = await mergePdfs(inputs, output);
      setShouldFocusResult(startedFromButtonRef.current);
      setLastResult(report);
      setCelebration((n) => n + 1);
      const onMergePage = viewRef.current === toolView(MERGE_TOOL_ID);
      if (onMergePage) {
        // SuccessCard replaces the form on this page; avoid popping a duplicate
        // bubble over its actions while still playing the completion chime.
        playSound("success");
      } else {
        say({
          tone: "celebrate",
          text: copy.mergeSuccess(report),
          actions: [
            {
              label: copy.viewPdf,
              onSelect: () => openDocument({ kind: "pdf", path: report.output }),
            },
            { label: copy.revealFile, onSelect: () => void revealOutput(report.output) },
          ],
        });
      }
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
      startedFromButtonRef.current = false;
      setIsMerging(false);
      setIsCancelling(false);
      setProgress(null);
      flushPendingAdditions();
    }
  }, [flushPendingAdditions, openDocument, playSound, revealOutput, say]);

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

  const value = useMemo<MergerValue>(
    () => ({
      rows,
      stats,
      isExpanding,
      isMerging,
      isCancelling,
      progress,
      lastResult,
      shouldFocusResult,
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
      resetForNewMerge,
      revealOutput,
      markFocusLeftStartButton,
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
      lastResult,
      shouldFocusResult,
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
      resetForNewMerge,
      revealOutput,
      markFocusLeftStartButton,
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
