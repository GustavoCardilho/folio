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
  cancelConversions,
  convertFiles,
  expandInputs,
  onConversionProgress,
  onNativeFileDrop,
  openInObsidian,
  pickInputFolders,
  pickPdfFiles,
  pickVaultFolder,
  revealFile,
} from "@/api";
import { useConfig } from "@/app/config";
import { toolView, useNavigation } from "@/app/navigation";
import { useUnsavedWork } from "@/app/unsaved";
import { useFolio, type FolioAction } from "@/folio/folio";
import type { LiveJobEvent } from "@/folio/live-events";
import { usePanel } from "@/panel/panel";
import { usePreferences } from "@/settings/preferences";
import {
  applyProgressBatch,
  clearFinishedRows,
  enqueueRows,
  failedRowItems,
  resetRowForRetry,
  resetRowsForRetry,
} from "@/state";
import { useReader } from "@/tools/markdown-reader/reader";
import { MERGE_TOOL_ID, useMerger } from "@/tools/merge-pdf/merger";
import type { ConvertFileItem, ConvertOptionsState, FileRow } from "@/types";
import {
  createBatchTracker,
  recordBatchEvents,
  trackBatch,
  untrackBatch,
  type BatchOutcome,
  type BatchTracker,
} from "./batch";
import { buildBatchSummary } from "./batch-summary";
import { batchMessage, copy } from "./copy";
import { dropMessage, isNotePath, mergeDropAction, noteDropMessage } from "./drop";

const CONVERTER_VIEW = toolView("pdf-to-markdown");
const MERGE_VIEW = toolView(MERGE_TOOL_ID);

/**
 * The converter's state lives above the pages so a running batch keeps its
 * queue (and still gets its celebration) while the user browses elsewhere.
 */
interface ConverterValue {
  rows: FileRow[];
  options: ConvertOptionsState;
  setOption: (key: keyof ConvertOptionsState, value: boolean) => void;
  /** True while files or folders are dragged over the converter window. */
  isDragging: boolean;
  /** True while Rust is expanding dropped/picked folders off the UI thread. */
  isExpanding: boolean;
  /** Bumped each time a batch finishes cleanly, to replay the celebration. */
  celebration: number;
  /** Latest settled batch outcome for the SuccessCard above the queue. */
  lastBatchOutcome: BatchOutcome | null;
  lastBatchSeq: number;
  /** True only when focus stayed on the button that started the batch. */
  shouldFocusBatchResult: boolean;
  dismissBatchOutcome: () => void;
  markStartButton: (button: HTMLElement | null) => void;
  submitPaths: (paths: string[]) => Promise<void>;
  chooseFiles: (sourceButton?: HTMLElement | null) => Promise<void>;
  chooseFolders: (sourceButton?: HTMLElement | null) => Promise<void>;
  retry: (row: FileRow, sourceButton?: HTMLElement | null) => Promise<void>;
  retryAllFailed: (sourceButton?: HTMLElement | null) => Promise<void>;
  cancelOne: (id: string) => Promise<void>;
  cancelAll: () => Promise<void>;
  clearFinished: () => void;
  readNote: (notePath: string) => void;
  openNote: (notePath: string) => Promise<void>;
  revealNote: (notePath: string) => Promise<void>;
  /** Pick the destination folder; `folder` overrides the current subfolder. */
  pickDestination: (folder?: string) => Promise<boolean>;
  /** Save a known destination path (such as `<Documents>/Folio`). */
  setDestinationPath: (vaultPath: string, folder?: string) => Promise<boolean>;
  saveFolder: (folder: string) => Promise<boolean>;
  /** Mirror a CLI/chat live convert job into the visible converter queue. */
  syncExternalConvert: (event: LiveJobEvent) => void;
}

const ConverterContext = createContext<ConverterValue | null>(null);

function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
}

function joinDisplayPath(vault: string, folder: string): string {
  const sep = vault.includes("\\") && !vault.includes("/") ? "\\" : "/";
  return `${vault.replace(/[\\/]+$/, "")}${sep}${folder}`;
}

let jobCounter = 0;
function nextJobId(): string {
  jobCounter += 1;
  return `job-${Date.now()}-${jobCounter}`;
}

function errorEvent(item: ConvertFileItem, message: string) {
  return {
    id: item.id,
    source: item.path,
    status: "error" as const,
    note: null,
    title: null,
    figures: null,
    warnings: [],
    error: message,
  };
}

export function ConverterProvider({ children }: { children: ReactNode }) {
  const { say, playSound } = useFolio();
  const { config, update } = useConfig();
  const { preferences } = usePreferences();
  const { view, navigate } = useNavigation();
  const { openDocument } = usePanel();
  const { openNote: readerOpenNote } = useReader();
  const { addExpandedPdfs: mergerAddExpandedPdfs } = useMerger();

  const [rows, setRows] = useState<FileRow[]>([]);
  const [options, setOptions] = useState<ConvertOptionsState>({
    keepAlignment: false,
    noImages: false,
    overwrite: false,
  });
  const [isDragging, setIsDragging] = useState(false);
  const [expandingCount, setExpandingCount] = useState(0);
  const [celebration, setCelebration] = useState(0);
  const [lastBatchOutcome, setLastBatchOutcome] = useState<BatchOutcome | null>(null);
  const [lastBatchSeq, setLastBatchSeq] = useState(0);
  const [shouldFocusBatchResult, setShouldFocusBatchResult] = useState(false);

  // Latest values for the long-lived native listeners and async flows.
  const configRef = useRef(config);
  configRef.current = config;
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const obsidianRef = useRef(preferences.obsidianEnabled);
  obsidianRef.current = preferences.obsidianEnabled;
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const viewRef = useRef(view);
  viewRef.current = view;
  const startButtonRef = useRef<HTMLElement | null>(null);
  const focusStayedOnStartRef = useRef(false);

  // Clear start-button focus tracking if the user moves focus elsewhere mid-batch.
  useEffect(() => {
    const onFocusOrPointer = (event: Event) => {
      if (!focusStayedOnStartRef.current) return;
      const btn = startButtonRef.current;
      if (btn && event.target instanceof Node && btn.contains(event.target)) return;
      focusStayedOnStartRef.current = false;
      startButtonRef.current = null;
    };
    window.addEventListener("pointerdown", onFocusOrPointer, true);
    window.addEventListener("focusin", onFocusOrPointer, true);
    return () => {
      window.removeEventListener("pointerdown", onFocusOrPointer, true);
      window.removeEventListener("focusin", onFocusOrPointer, true);
    };
  }, []);

  const markStartButton = useCallback((button: HTMLElement | null) => {
    startButtonRef.current = button;
    focusStayedOnStartRef.current =
      button !== null && document.activeElement === button;
  }, []);

  const dismissBatchOutcome = useCallback(() => {
    setLastBatchOutcome(null);
    setShouldFocusBatchResult(false);
  }, []);

  /** A config save still in flight: conversions wait for it, like the CLI expects. */
  const pendingSave = useRef<Promise<unknown> | null>(null);
  /** Batch tracker independent of visible rows (survives clearing finished rows). */
  const batchTracker = useRef<BatchTracker>(createBatchTracker());

  useEffect(() => {
    if (view !== CONVERTER_VIEW) setIsDragging(false);
  }, [view]);

  const track = useCallback(<T,>(save: Promise<T>): Promise<T> => {
    pendingSave.current = save;
    void save.finally(() => {
      if (pendingSave.current === save) pendingSave.current = null;
    });
    return save;
  }, []);

  const readNote = useCallback(
    (notePath: string) => {
      openDocument({ kind: "note", path: notePath });
    },
    [openDocument],
  );

  const openNote = useCallback(
    async (notePath: string) => {
      try {
        await openInObsidian(notePath);
      } catch (err) {
        say({ tone: "error", text: copy.openError, detail: formatError(err) });
      }
    },
    [say],
  );

  const revealNote = useCallback(
    async (notePath: string) => {
      try {
        await revealFile(notePath);
      } catch (err) {
        say({ tone: "error", text: copy.revealError, detail: formatError(err) });
      }
    },
    [say],
  );

  const announceBatchOutcome = useCallback(
    (outcome: BatchOutcome) => {
      const { tone, text } = batchMessage(outcome);
      const summary = buildBatchSummary(outcome, null);
      const onConverterPage = viewRef.current === CONVERTER_VIEW;

      if (tone === "celebrate") setCelebration((n) => n + 1);

      if (summary) {
        const shouldFocus = onConverterPage && focusStayedOnStartRef.current;
        focusStayedOnStartRef.current = false;
        startButtonRef.current = null;
        setShouldFocusBatchResult(shouldFocus);
        setLastBatchOutcome(outcome);
        setLastBatchSeq((n) => n + 1);
      } else {
        setLastBatchOutcome(null);
        setShouldFocusBatchResult(false);
      }

      // When SuccessCard is visible on the converter page, play the matching sound
      // without popping a duplicate bubble over the card or queue actions.
      if (onConverterPage && summary) {
        playSound(tone === "error" ? "error" : tone === "celebrate" || tone === "success" ? "success" : "message");
        return;
      }

      const actions: FolioAction[] = [];
      const firstNote = outcome.notes[0];
      if (firstNote && tone !== "error") {
        actions.push({ label: copy.readNote, onSelect: () => readNote(firstNote) });
        if (obsidianRef.current) {
          actions.push({ label: copy.openInObsidian, onSelect: () => void openNote(firstNote) });
        }
      }
      say({
        tone,
        text,
        detail: outcome.errors > 0 ? (outcome.firstError ?? undefined) : undefined,
        actions: actions.length > 0 ? actions : undefined,
      });
    },
    [openNote, playSound, readNote, say],
  );

  const announceRef = useRef(announceBatchOutcome);
  announceRef.current = announceBatchOutcome;

  const runBatch = useCallback(
    async (items: ConvertFileItem[]) => {
      if (items.length === 0) return;
      setLastBatchOutcome(null);
      setShouldFocusBatchResult(false);
      const ids = items.map((item) => item.id);
      const batchId = trackBatch(batchTracker.current, ids);
      try {
        const { keepAlignment, noImages, overwrite } = optionsRef.current;
        await convertFiles({ files: items, keepAlignment, noImages, overwrite });
      } catch (err) {
        // The batch never started: untrack it, mark its rows and say it once, here.
        untrackBatch(batchTracker.current, batchId);
        const message = formatError(err);
        const errorEvents = items.map((item) => errorEvent(item, message));
        setRows((prev) => applyProgressBatch(prev, errorEvents));
        say({ tone: "error", text: copy.convertError, detail: message });
      }
    },
    [say],
  );

  const submitPaths = useCallback(
    async (rawPaths: string[]) => {
      if (pendingSave.current) await pendingSave.current;
      if (!configRef.current.vault || rawPaths.length === 0) return;

      setExpandingCount((n) => n + 1);
      let pdfs: string[];
      let ignored: number;
      try {
        const expanded = await expandInputs(rawPaths);
        pdfs = expanded.pdfs;
        ignored = expanded.ignored;
      } catch (err) {
        say({ tone: "error", text: copy.expandError, detail: formatError(err) });
        return;
      } finally {
        setExpandingCount((n) => Math.max(0, n - 1));
      }

      if (pdfs.length === 0) {
        say({ tone: "info", text: ignored > 0 ? copy.ignoredNonPdf(ignored) : copy.noPdf });
        return;
      }
      if (ignored > 0) say({ tone: "info", text: copy.ignoredNonPdf(ignored) });

      // Build the new rows alone, then prepend them: newest submissions on top.
      const { rows: added, items } = enqueueRows([], pdfs, nextJobId);
      setRows((prev) => (prev.length === 0 ? added : [...added, ...prev]));
      await runBatch(items);
    },
    [runBatch, say],
  );

  /** PDFs the user asked to convert before there was a destination. */
  const waiting = useRef<string[]>([]);

  useEffect(() => {
    if (!config.vault || waiting.current.length === 0) return;
    const paths = waiting.current;
    waiting.current = [];
    void submitPaths(paths);
  }, [config.vault, submitPaths]);

  /**
   * Files dropped where the converter is not listening: another page, or its
   * own page before there is a destination. Folio says what it got and offers
   * the next step; nothing is converted without a click.
   */
  const offerDropped = useCallback(
    async (paths: string[]) => {
      const notes = paths.filter(isNotePath);
      if (notes.length > 0) {
        const { text, action } = noteDropMessage(notes.length);
        say({ text, actions: [{ label: action, onSelect: () => readerOpenNote(notes[0]) }] });
      }
      const others = paths.filter((path) => !isNotePath(path));
      if (others.length === 0) return;

      let expanded: { pdfs: string[]; ignored: number };
      try {
        expanded = await expandInputs(others);
      } catch (err) {
        say({ tone: "error", text: copy.expandError, detail: formatError(err) });
        return;
      }
      const count = expanded.pdfs.length;
      const { text, action } = dropMessage(count, configRef.current.vault !== null);
      const mergeAction = mergeDropAction(count);
      const convert = () => {
        navigate(CONVERTER_VIEW);
        // The destination may have been chosen since the message appeared.
        if (configRef.current.vault) void submitPaths(others);
        else waiting.current = [...waiting.current, ...others];
      };
      const merge = () => {
        navigate(MERGE_VIEW);
        mergerAddExpandedPdfs(expanded.pdfs, expanded.ignored);
      };
      const actions: FolioAction[] = [];
      if (action) actions.push({ label: action, onSelect: convert });
      if (mergeAction) actions.push({ label: mergeAction, onSelect: merge });
      say({ text, actions: actions.length > 0 ? actions : undefined });
    },
    [mergerAddExpandedPdfs, navigate, readerOpenNote, say, submitPaths],
  );

  const chooseFiles = useCallback(
    async (sourceButton?: HTMLElement | null) => {
      markStartButton(sourceButton ?? null);
      try {
        const paths = await pickPdfFiles();
        if (paths.length > 0) await submitPaths(paths);
        else markStartButton(null);
      } catch (err) {
        markStartButton(null);
        say({ tone: "error", text: copy.pickError, detail: formatError(err) });
      }
    },
    [markStartButton, say, submitPaths],
  );

  const chooseFolders = useCallback(
    async (sourceButton?: HTMLElement | null) => {
      markStartButton(sourceButton ?? null);
      try {
        const paths = await pickInputFolders();
        if (paths.length > 0) await submitPaths(paths);
        else markStartButton(null);
      } catch (err) {
        markStartButton(null);
        say({ tone: "error", text: copy.pickError, detail: formatError(err) });
      }
    },
    [markStartButton, say, submitPaths],
  );

  const retry = useCallback(
    async (row: FileRow, sourceButton?: HTMLElement | null) => {
      markStartButton(sourceButton ?? null);
      setRows((prev) => resetRowForRetry(prev, row.id));
      await runBatch([{ id: row.id, path: row.source }]);
    },
    [markStartButton, runBatch],
  );

  const retryAllFailed = useCallback(
    async (sourceButton?: HTMLElement | null) => {
      const items = failedRowItems(rowsRef.current);
      if (items.length === 0) return;
      markStartButton(sourceButton ?? null);
      setRows((prev) =>
        resetRowsForRetry(
          prev,
          items.map((item) => item.id),
        ),
      );
      await runBatch(items);
    },
    [markStartButton, runBatch],
  );

  const cancelOne = useCallback(
    async (id: string) => {
      try {
        await cancelConversions([id]);
      } catch (err) {
        say({ tone: "error", text: copy.cancelError, detail: formatError(err) });
      }
    },
    [say],
  );

  const cancelAll = useCallback(async () => {
    try {
      await cancelConversions(null);
    } catch (err) {
      say({ tone: "error", text: copy.cancelError, detail: formatError(err) });
    }
  }, [say]);

  const clearFinished = useCallback(() => {
    setRows((prev) => {
      const next = clearFinishedRows(prev);
      if (next.length === 0) {
        setLastBatchOutcome(null);
        setShouldFocusBatchResult(false);
      }
      return next;
    });
  }, []);

  const setOption = useCallback(
    (key: keyof ConvertOptionsState, value: boolean) => {
      playSound("toggle");
      setOptions((prev) => ({ ...prev, [key]: value }));
    },
    [playSound],
  );

  const setDestinationPath = useCallback(
    async (vaultPath: string, folderOverride?: string): Promise<boolean> => {
      const folder = folderOverride ?? configRef.current.folder;
      const saved = await track(update({ vault: vaultPath, folder }));
      if (saved?.vault) {
        say({
          tone: "success",
          text: copy.destinationSaved(joinDisplayPath(saved.vault, saved.folder)),
        });
        return true;
      }
      return false;
    },
    [say, track, update],
  );

  const pickDestination = useCallback(
    async (folderOverride?: string): Promise<boolean> => {
      let selected: string | null;
      try {
        selected = await pickVaultFolder(configRef.current.vault);
      } catch (err) {
        say({ tone: "error", text: copy.pickError, detail: formatError(err) });
        return false;
      }
      if (!selected) return false;
      return setDestinationPath(selected, folderOverride);
    },
    [say, setDestinationPath],
  );

  const saveFolder = useCallback(
    async (folder: string): Promise<boolean> => {
      const current = configRef.current;
      if (!current.vault || folder.trim() === current.folder) return false;
      const saved = await track(update({ vault: current.vault, folder }));
      return saved !== null;
    },
    [track, update],
  );

  // Batched conversion progress from the Rust side.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onConversionProgress((events) => {
      if (events.length === 0) return;
      setRows((prev) => applyProgressBatch(prev, events));
      const settled = recordBatchEvents(batchTracker.current, events);
      for (const outcome of settled) {
        announceRef.current(outcome);
      }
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

  // Native drag and drop: on the converter page a drop converts, elsewhere it is offered.
  useEffect(() => {
    const prevent = (event: Event) => event.preventDefault();
    window.addEventListener("dragover", prevent);
    window.addEventListener("drop", prevent);

    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onNativeFileDrop({
      onDragStateChange(dragging) {
        if (viewRef.current !== CONVERTER_VIEW || !configRef.current.vault) return;
        setIsDragging(dragging);
      },
      onDrop(paths) {
        playSound("drop");
        if (viewRef.current === CONVERTER_VIEW && configRef.current.vault) void submitPaths(paths);
        else void offerDropped(paths);
      },
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});

    return () => {
      cancelled = true;
      unlisten?.();
      window.removeEventListener("dragover", prevent);
      window.removeEventListener("drop", prevent);
    };
  }, [offerDropped, playSound, submitPaths]);

  const isExpanding = expandingCount > 0;
  const hasActiveConversions = useMemo(
    () => rows.some((r) => r.status === "queued" || r.status === "converting"),
    [rows],
  );
  useUnsavedWork(view === CONVERTER_VIEW && (hasActiveConversions || isExpanding));

  const syncExternalConvert = useCallback((event: LiveJobEvent) => {
    if (event.origin === "app" || event.tool !== "convert") return;
    const sources = event.inputs.length > 0 ? event.inputs : event.outputs;
    if (sources.length === 0) return;

    setRows((prev) => {
      const next = [...prev];
      for (let i = 0; i < sources.length; i += 1) {
        const source = sources[i];
        const id = `live-${event.run}-${i}`;
        const output = event.outputs[i] ?? (sources.length === 1 ? event.outputs[0] : null) ?? null;
        const status: FileRow["status"] =
          event.phase === "done"
            ? "written"
            : event.phase === "failed"
              ? "error"
              : i < event.done
                ? "written"
                : i === event.done
                  ? "converting"
                  : "queued";
        const fileName = source.split(/[\\/]/).at(-1) || source;
        const row: FileRow = {
          id,
          source,
          fileName,
          status,
          note: status === "written" ? output : null,
          title: null,
          figures: null,
          warnings: [],
          error: status === "error" ? event.message : null,
          skipReason: null,
        };
        const existing = next.findIndex((r) => r.id === id);
        if (existing >= 0) next[existing] = { ...next[existing], ...row };
        else next.unshift(row);
      }
      return next;
    });
  }, []);

  const value = useMemo<ConverterValue>(
    () => ({
      rows,
      options,
      setOption,
      isDragging,
      isExpanding,
      celebration,
      lastBatchOutcome,
      lastBatchSeq,
      shouldFocusBatchResult,
      dismissBatchOutcome,
      markStartButton,
      submitPaths,
      chooseFiles,
      chooseFolders,
      retry,
      retryAllFailed,
      cancelOne,
      cancelAll,
      clearFinished,
      readNote,
      openNote,
      revealNote,
      pickDestination,
      setDestinationPath,
      saveFolder,
      syncExternalConvert,
    }),
    [
      rows,
      options,
      setOption,
      isDragging,
      isExpanding,
      celebration,
      lastBatchOutcome,
      lastBatchSeq,
      shouldFocusBatchResult,
      dismissBatchOutcome,
      markStartButton,
      submitPaths,
      chooseFiles,
      chooseFolders,
      retry,
      retryAllFailed,
      cancelOne,
      cancelAll,
      clearFinished,
      readNote,
      openNote,
      revealNote,
      pickDestination,
      setDestinationPath,
      saveFolder,
      syncExternalConvert,
    ],
  );

  return <ConverterContext.Provider value={value}>{children}</ConverterContext.Provider>;
}

export function useConverter(): ConverterValue {
  const ctx = useContext(ConverterContext);
  if (!ctx) throw new Error("useConverter must be used inside ConverterProvider");
  return ctx;
}
