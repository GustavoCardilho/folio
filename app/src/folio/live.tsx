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

import { useNavigation } from "@/app/navigation";
import { useHasUnsavedWork } from "@/app/unsaved";
import { usePanel } from "@/panel/panel";
import { useReader } from "@/tools/markdown-reader/reader";
import { usePdfReader } from "@/tools/pdf-reader/reader";
import { useConverter } from "@/tools/pdf-to-markdown/converter";
import { findTool } from "@/tools/registry";
import { useChat } from "./chat";
import { basenameOfPath } from "./chat-logic";
import { useFolio } from "./folio";
import {
  applyLiveJobEvent,
  liveDocumentKind,
  onLiveEvents,
  resolveLiveAction,
  shouldRefreshFromLiveEvent,
  type LiveEvent,
  type LiveJobState,
  type LiveOpenEvent,
  type LiveShowEvent,
} from "./live-events";

export interface LiveEventsContextValue {
  liveJobs: LiveJobState[];
  dismissLiveJob: (run: string) => void;
  clearLiveJobs: () => void;
}

const LiveEventsContext = createContext<LiveEventsContextValue | null>(null);

/**
 * Listens to backend `live-events` (design section 5):
 * - `open` and `show` act immediately unless the current page has unsaved work
 *   (in which case Folio offers them as an action bubble).
 * - `job` events from CLI/chat/automation appear as one updating card per run
 *   in Folio's feed; `origin: "app"` jobs are never announced twice.
 * - Completed jobs refresh the notes library, converter queue, and PDF recents.
 */
export function LiveEventsProvider({ children }: { children: ReactNode }) {
  const { say, playSound } = useFolio();
  const { openDocument } = usePanel();
  const { openTool } = useNavigation();
  const hasUnsavedWork = useHasUnsavedWork();
  const { openNote, refreshLibrary } = useReader();
  const { openPdfInReader, refreshRecentFromPath } = usePdfReader();
  const { syncExternalConvert } = useConverter();
  const { recordChatJobOutputs, setHasActiveLiveJob } = useChat();

  const [liveJobs, setLiveJobs] = useState<LiveJobState[]>([]);
  const hasUnsavedRef = useRef(hasUnsavedWork);
  hasUnsavedRef.current = hasUnsavedWork;

  // Keep the mascot's "working" indicator in sync with external live jobs.
  useEffect(() => {
    const active = liveJobs.some((j) => j.phase === "started" || j.phase === "progress");
    setHasActiveLiveJob(active);
  }, [liveJobs, setHasActiveLiveJob]);

  const executeOpen = useCallback(
    (event: LiveOpenEvent) => {
      const kind = liveDocumentKind(event.path);
      if (!kind) return;
      if (kind === "pdf") {
        openDocument({ kind: "pdf", path: event.path, page: event.page ?? undefined });
      } else {
        openDocument({ kind: "note", path: event.path });
      }
    },
    [openDocument],
  );

  const executeShow = useCallback(
    (event: LiveShowEvent) => {
      if (event.tool === "markdown-reader" && event.files[0]) {
        openNote(event.files[0]);
        return;
      }
      if (event.tool === "pdf-reader" && event.files[0]) {
        openPdfInReader(event.files[0]);
        return;
      }
      const tool = findTool(event.tool);
      if (!tool) return;
      openTool(tool.id, event.files);
    },
    [openNote, openPdfInReader, openTool],
  );

  const handleEvent = useCallback(
    (event: LiveEvent) => {
      if (event.type === "open") {
        const kind = liveDocumentKind(event.path);
        if (!kind) return;
        const mode = resolveLiveAction(event, hasUnsavedRef.current);
        if (mode === "execute") {
          executeOpen(event);
        } else {
          const name = basenameOfPath(event.path);
          say({
            tone: "info",
            text: `Pronto para abrir ${name} no painel.`,
            actions: [
              {
                label: kind === "pdf" ? "Ver PDF" : "Ler nota",
                onSelect: () => executeOpen(event),
              },
            ],
          });
        }
        return;
      }

      if (event.type === "show") {
        const tool = findTool(event.tool);
        if (!tool) return;
        const mode = resolveLiveAction(event, hasUnsavedRef.current);
        if (mode === "execute") {
          executeShow(event);
        } else {
          say({
            tone: "info",
            text: `Você tem alterações em andamento aqui. Quer ir para ${tool.name}?`,
            actions: [
              {
                label: `Abrir ${tool.name}`,
                onSelect: () => executeShow(event),
              },
            ],
          });
        }
        return;
      }

      if (event.type === "job") {
        // Update feed card (app-origin jobs are ignored inside applyLiveJobEvent).
        if (event.origin !== "app") {
          setLiveJobs((prev) => applyLiveJobEvent(prev, event));
          if (event.phase === "done") playSound("success");
          else if (event.phase === "failed") playSound("error");
        }

        // Refresh library, queue, recents, and chat outputs.
        const refresh = shouldRefreshFromLiveEvent(event);
        if (refresh.notes) refreshLibrary();
        for (const pdfPath of refresh.pdfs) {
          refreshRecentFromPath(pdfPath);
        }
        if (refresh.converterJob) {
          syncExternalConvert(event);
        }
        if (refresh.chatOutputs.length > 0) {
          recordChatJobOutputs(refresh.chatOutputs);
        }
      }
    },
    [
      executeOpen,
      executeShow,
      playSound,
      recordChatJobOutputs,
      refreshLibrary,
      refreshRecentFromPath,
      say,
      syncExternalConvert,
    ],
  );

  const handleEventRef = useRef(handleEvent);
  handleEventRef.current = handleEvent;

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onLiveEvents((events) => {
      for (const ev of events) {
        handleEventRef.current(ev);
      }
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const dismissLiveJob = useCallback((run: string) => {
    setLiveJobs((prev) => prev.filter((j) => j.run !== run));
  }, []);

  const clearLiveJobs = useCallback(() => {
    setLiveJobs([]);
  }, []);

  const value = useMemo<LiveEventsContextValue>(
    () => ({ liveJobs, dismissLiveJob, clearLiveJobs }),
    [liveJobs, dismissLiveJob, clearLiveJobs],
  );

  return <LiveEventsContext.Provider value={value}>{children}</LiveEventsContext.Provider>;
}

export function useLiveEvents(): LiveEventsContextValue {
  const ctx = useContext(LiveEventsContext);
  if (!ctx) throw new Error("useLiveEvents must be used inside LiveEventsProvider");
  return ctx;
}
