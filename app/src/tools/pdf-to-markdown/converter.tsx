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
  convertFiles,
  onConversionProgress,
  onNativeFileDrop,
  openInObsidian,
  pickPdfFiles,
  pickVaultFolder,
} from "@/api";
import { useConfig } from "@/app/config";
import { useFolio, type FolioAction } from "@/folio/folio";
import { usePreferences } from "@/settings/preferences";
import {
  applyProgressEvent,
  clearFinishedRows,
  enqueueRows,
  partitionPdfPaths,
  resetRowForRetry,
} from "@/state";
import type { ConvertFileItem, ConvertOptionsState, FileRow } from "@/types";
import { settleBatch } from "./batch";
import { batchMessage, copy } from "./copy";

/**
 * The converter's state lives above the pages so a running batch keeps its
 * queue (and still gets its celebration) while the user browses elsewhere.
 */
interface ConverterValue {
  rows: FileRow[];
  options: ConvertOptionsState;
  setOption: (key: keyof ConvertOptionsState, value: boolean) => void;
  /** True while files are dragged over the window (native drag and drop). */
  isDragging: boolean;
  /** Bumped each time a batch finishes cleanly, to replay the celebration. */
  celebration: number;
  submitPaths: (paths: string[]) => Promise<void>;
  chooseFiles: () => Promise<void>;
  retry: (row: FileRow) => Promise<void>;
  clearFinished: () => void;
  openNote: (notePath: string) => Promise<void>;
  /** Pick the destination folder; `folder` overrides the current subfolder. */
  pickDestination: (folder?: string) => Promise<void>;
  saveFolder: (folder: string) => Promise<void>;
}

const ConverterContext = createContext<ConverterValue | null>(null);

function formatError(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  return String(err);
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

  const [rows, setRows] = useState<FileRow[]>([]);
  const [options, setOptions] = useState<ConvertOptionsState>({
    keepAlignment: false,
    noImages: false,
    overwrite: false,
  });
  const [isDragging, setIsDragging] = useState(false);
  const [celebration, setCelebration] = useState(0);

  // Latest values for the long-lived native listeners and async flows.
  const configRef = useRef(config);
  configRef.current = config;
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const obsidianRef = useRef(preferences.obsidianEnabled);
  obsidianRef.current = preferences.obsidianEnabled;

  /** A config save still in flight: conversions wait for it, like the CLI expects. */
  const pendingSave = useRef<Promise<unknown> | null>(null);
  /** Batches (ids submitted together) waiting to be summarized. */
  const batches = useRef<string[][]>([]);

  const track = useCallback(<T,>(save: Promise<T>): Promise<T> => {
    pendingSave.current = save;
    void save.finally(() => {
      if (pendingSave.current === save) pendingSave.current = null;
    });
    return save;
  }, []);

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

  const runBatch = useCallback(
    async (items: ConvertFileItem[]) => {
      const ids = items.map((item) => item.id);
      batches.current.push(ids);
      try {
        const { keepAlignment, noImages, overwrite } = optionsRef.current;
        await convertFiles({ files: items, keepAlignment, noImages, overwrite });
      } catch (err) {
        // The batch never started: mark its rows and say it once, here.
        batches.current = batches.current.filter((batch) => batch !== ids);
        const message = formatError(err);
        setRows((prev) => items.reduce((acc, item) => applyProgressEvent(acc, errorEvent(item, message)), prev));
        say({ tone: "error", text: copy.convertError, detail: message });
      }
    },
    [say],
  );

  const submitPaths = useCallback(
    async (rawPaths: string[]) => {
      if (pendingSave.current) await pendingSave.current;
      if (!configRef.current.vault) return;

      const { pdfs, ignoredCount } = partitionPdfPaths(rawPaths);
      if (pdfs.length === 0) {
        say({ tone: "info", text: ignoredCount > 0 ? copy.ignoredNonPdf(ignoredCount) : copy.noPdf });
        return;
      }
      if (ignoredCount > 0) say({ tone: "info", text: copy.ignoredNonPdf(ignoredCount) });

      // Build the new rows alone, then prepend them: newest submissions on top.
      const { rows: added, items } = enqueueRows([], pdfs, nextJobId);
      setRows((prev) => [...added, ...prev]);
      await runBatch(items);
    },
    [runBatch, say],
  );

  const chooseFiles = useCallback(async () => {
    try {
      const paths = await pickPdfFiles();
      if (paths.length > 0) await submitPaths(paths);
    } catch (err) {
      say({ tone: "error", text: copy.pickError, detail: formatError(err) });
    }
  }, [say, submitPaths]);

  const retry = useCallback(
    async (row: FileRow) => {
      setRows((prev) => resetRowForRetry(prev, row.id));
      await runBatch([{ id: row.id, path: row.source }]);
    },
    [runBatch],
  );

  const clearFinished = useCallback(() => {
    setRows((prev) => clearFinishedRows(prev));
  }, []);

  const setOption = useCallback(
    (key: keyof ConvertOptionsState, value: boolean) => {
      playSound("toggle");
      setOptions((prev) => ({ ...prev, [key]: value }));
    },
    [playSound],
  );

  const pickDestination = useCallback(
    async (folderOverride?: string) => {
      let selected: string | null;
      try {
        selected = await pickVaultFolder(configRef.current.vault);
      } catch (err) {
        say({ tone: "error", text: copy.pickError, detail: formatError(err) });
        return;
      }
      if (!selected) return;
      const folder = folderOverride ?? configRef.current.folder;
      const saved = await track(update({ vault: selected, folder }));
      if (saved?.vault) {
        say({ tone: "success", text: copy.destinationSaved(`${saved.vault}/${saved.folder}`) });
      }
    },
    [say, track, update],
  );

  const saveFolder = useCallback(
    async (folder: string) => {
      const current = configRef.current;
      if (!current.vault || folder.trim() === current.folder) return;
      await track(update({ vault: current.vault, folder }));
    },
    [track, update],
  );

  // Conversion progress from the Rust side.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onConversionProgress((event) => setRows((prev) => applyProgressEvent(prev, event)))
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {
        // Outside Tauri (a plain browser) there are no events to listen to.
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // Native drag and drop: the whole window is a drop target once a destination exists.
  useEffect(() => {
    const prevent = (event: Event) => event.preventDefault();
    window.addEventListener("dragover", prevent);
    window.addEventListener("drop", prevent);

    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onNativeFileDrop({
      onDragStateChange(dragging) {
        if (!configRef.current.vault) return;
        setIsDragging(dragging);
      },
      onDrop(paths) {
        if (!configRef.current.vault) return;
        playSound("drop");
        void submitPaths(paths);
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
  }, [playSound, submitPaths]);

  // Summarize each batch once all of its rows have settled.
  useEffect(() => {
    if (batches.current.length === 0) return;
    const still: string[][] = [];
    for (const ids of batches.current) {
      const outcome = settleBatch(rows, ids);
      if (!outcome) {
        still.push(ids);
        continue;
      }
      const { tone, text } = batchMessage(outcome);
      const actions: FolioAction[] = [];
      const firstNote = outcome.notes[0];
      if (firstNote && obsidianRef.current && tone !== "error") {
        actions.push({ label: copy.openInObsidian, onSelect: () => void openNote(firstNote) });
      }
      say({
        tone,
        text,
        detail: outcome.errors > 0 ? (outcome.firstError ?? undefined) : undefined,
        actions: actions.length > 0 ? actions : undefined,
      });
      if (tone === "celebrate") setCelebration((n) => n + 1);
    }
    batches.current = still;
  }, [rows, say, openNote]);

  const value = useMemo<ConverterValue>(
    () => ({
      rows,
      options,
      setOption,
      isDragging,
      celebration,
      submitPaths,
      chooseFiles,
      retry,
      clearFinished,
      openNote,
      pickDestination,
      saveFolder,
    }),
    [
      rows,
      options,
      setOption,
      isDragging,
      celebration,
      submitPaths,
      chooseFiles,
      retry,
      clearFinished,
      openNote,
      pickDestination,
      saveFolder,
    ],
  );

  return <ConverterContext.Provider value={value}>{children}</ConverterContext.Provider>;
}

export function useConverter(): ConverterValue {
  const ctx = useContext(ConverterContext);
  if (!ctx) throw new Error("useConverter must be used inside ConverterProvider");
  return ctx;
}
