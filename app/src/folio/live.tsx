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

import { useNavigation, type ViewId } from "@/app/navigation";
import { usePanel } from "@/panel/panel";
import { useReader } from "@/tools/markdown-reader/reader";
import { usePdfReader } from "@/tools/pdf-reader/reader";
import { useConverter } from "@/tools/pdf-to-markdown/converter";
import { findTool } from "@/tools/registry";
import { useChatActions, useChatStatus } from "./chat";
import { basenameOfPath } from "./chat-logic";
import { useFolio } from "./folio";
import {
  applyLiveJobEvent,
  isLiveJobRunning,
  liveDocumentKind,
  onLiveEvents,
  resolveLiveAction,
  settleChatJobs,
  shouldRefreshFromLiveEvent,
  startsWork,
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

/** What else `show` can open, besides the tools. */
const PAGES: Record<string, { name: string; view: ViewId } | undefined> = {
  automations: { name: "Gatilhos", view: "agents:triggers" },
  flows: { name: "Fluxos", view: "flows" },
};

const LiveEventsContext = createContext<LiveEventsContextValue | null>(null);

/**
 * Listens to backend `live-events` (design section 5):
 * - `open` acts at once in the side panel; `show` too, unless the page has work
 *   that would be lost: then Folio offers it.
 * - `job` events from CLI/chat/automation appear as one updating card per run
 *   in Folio's feed; `origin: "app"` jobs are never announced twice.
 * - Completed jobs refresh the notes library, converter queue, and PDF recents.
 */
export function LiveEventsProvider({ children }: { children: ReactNode }) {
  const { say, playSound } = useFolio();
  const { openDocument, chatAlone } = usePanel();
  const { navigate, openTool, hasUnsavedWork } = useNavigation();
  const { openNote, refreshLibrary } = useReader();
  const { openPdfInReader, refreshRecentFromPath } = usePdfReader();
  const { syncExternalConvert } = useConverter();
  const { recordChatJobOutputs, setHasActiveLiveJob } = useChatActions();
  const { isRunning } = useChatStatus();

  const [liveJobs, setLiveJobs] = useState<LiveJobState[]>([]);

  // Keep the mascot's "working" indicator in sync with external live jobs.
  useEffect(() => {
    setHasActiveLiveJob(liveJobs.some(isLiveJobRunning));
  }, [liveJobs, setHasActiveLiveJob]);

  // The agent's commands end with its turn; give their last events time to arrive.
  useEffect(() => {
    if (isRunning) return;
    const timer = window.setTimeout(() => setLiveJobs((prev) => settleChatJobs(prev)), 2_000);
    return () => window.clearTimeout(timer);
  }, [isRunning]);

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
      const page = PAGES[event.tool];
      if (page) {
        navigate(page.view);
        return;
      }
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
    [navigate, openNote, openPdfInReader, openTool],
  );

  /** Running jobs whose card was put away: only their result shows again. */
  const dismissedRef = useRef(new Set<string>());

  const handleEvent = useCallback(
    (event: LiveEvent) => {
      if (event.type === "open") {
        const kind = liveDocumentKind(event.path);
        if (chatAlone && kind) {
          // No room for both: the conversation stays and the document waits in a chip.
          if (isRunning) {
            recordChatJobOutputs([event.path]);
          } else {
            say({
              tone: "info",
              text: `${basenameOfPath(event.path)} está pronto para abrir.`,
              actions: [
                { label: kind === "pdf" ? "Ver PDF" : "Ler nota", onSelect: () => executeOpen(event) },
              ],
            });
          }
          return;
        }
        executeOpen(event);
        return;
      }

      if (event.type === "show") {
        const name = PAGES[event.tool]?.name ?? findTool(event.tool)?.name;
        if (!name) return;
        const mode = resolveLiveAction(event, hasUnsavedWork());
        if (mode === "execute") {
          executeShow(event);
        } else if (startsWork(event) && !hasUnsavedWork()) {
          const { files } = event;
          say({
            tone: "info",
            text: `Quer converter ${files.length === 1 ? basenameOfPath(files[0]) : `${files.length} arquivos`} em nota?`,
            actions: [{ label: "Converter", onSelect: () => executeShow(event) }],
          });
        } else {
          say({
            tone: "info",
            pageOffer: true,
            text: `Quer ir para ${name}? O que você começou nesta página vai se perder.`,
            actions: [
              {
                label: `Abrir ${name}`,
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
          const running = isLiveJobRunning(event);
          if (running && dismissedRef.current.has(event.run)) return;
          dismissedRef.current.delete(event.run);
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
      chatAlone,
      executeShow,
      hasUnsavedWork,
      isRunning,
      navigate,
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
    dismissedRef.current.add(run);
    setLiveJobs((prev) => prev.filter((j) => j.run !== run));
  }, []);

  const clearLiveJobs = useCallback(() => {
    for (const job of liveJobs) dismissedRef.current.add(job.run);
    setLiveJobs([]);
  }, [liveJobs]);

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
