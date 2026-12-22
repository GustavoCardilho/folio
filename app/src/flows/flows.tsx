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

import { flowView, useNavigation } from "@/app/navigation";
import { useFolio, type FolioTone } from "@/folio/folio";
import { documentKindForPath } from "@/folio/chat-logic";
import { usePanel } from "@/panel/panel";
import { usePreferences } from "@/settings/preferences";
import { errorDetail, errorText, flowsClient, type FlowsClient } from "./client";
import { indexCatalogue, type Catalogue } from "./graph";
import { applyEvent, forgetOld, settleWaiting, viewOfRecord, waitingFrom, type RunMap } from "./runs";
import type {
  Flow,
  FlowDetails,
  FlowEvent,
  FlowTemplate,
  FlowAnswer,
  FlowRun,
  WaitingRun,
} from "./types";

interface FlowsValue {
  /** `null` until the app told which steps exist. */
  catalogue: Catalogue | null;
  templates: FlowTemplate[];
  flows: FlowDetails[] | null;
  loadError: string | null;
  reload: () => Promise<void>;
  /** Save a new flow and open it. */
  create: (flow: Flow) => Promise<void>;
  setEnabled: (id: string, enabled: boolean) => Promise<FlowDetails | null>;
  remove: (id: string) => Promise<boolean>;
  run: (id: string, files: string[]) => Promise<string | null>;
  test: (id: string, files: string[]) => Promise<{ runId: string; folder: string } | null>;
  cancel: (runId: string) => void;
  /** Rejects, so the form can say why and keep the question open. */
  answer: (runId: string, pauseId: string, answer: FlowAnswer) => Promise<void>;
  /** Show a run that started before this page did. */
  adoptRuns: (runs: FlowRun[]) => void;
  /** Hear every event as it arrives; returns how to stop. */
  listen: (handler: (event: FlowEvent) => void) => () => void;
  withClient: <T>(ask: (client: FlowsClient) => Promise<T>) => Promise<T>;
}

interface RunsValue {
  runs: RunMap;
  waiting: WaitingRun[];
}

const FlowsContext = createContext<FlowsValue | null>(null);
const RunsContext = createContext<RunsValue | null>(null);

/** Progress reaches the screen at most this often. */
const FRAME_MS = 60;

const DISABLED_WORDS = {
  too_many_runs: "começou vezes demais em uma hora",
  failures: "deu errado três vezes seguidas",
  invalid: "ficou com algo para arrumar",
} as const;

export const count = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

/** Holds the flows, their runs and what waits for the user above navigation. */
export function FlowsProvider({ children }: { children: ReactNode }) {
  const { view, navigate, hasUnsavedWork } = useNavigation();
  const { say } = useFolio();
  const { openDocument } = usePanel();
  const { preferences } = usePreferences();
  const [catalogue, setCatalogue] = useState<Catalogue | null>(null);
  const [templates, setTemplates] = useState<FlowTemplate[]>([]);
  const [flows, setFlows] = useState<FlowDetails[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [live, setLive] = useState<RunsValue>({ runs: {}, waiting: [] });

  // Events come faster than React draws: the ref is the truth, state its picture.
  const liveRef = useRef(live);
  const frame = useRef<number | null>(null);
  const commit = useCallback((next: RunsValue) => {
    if (next.runs === liveRef.current.runs && next.waiting === liveRef.current.waiting) return;
    liveRef.current = next;
    frame.current ??= window.setTimeout(() => {
      frame.current = null;
      setLive(liveRef.current);
    }, FRAME_MS);
  }, []);
  const viewRef = useRef(view);
  viewRef.current = view;
  const listeners = useRef(new Set<(event: FlowEvent) => void>());
  /** Runs that already said something for themselves. */
  const spoke = useRef(new Set<string>());

  const withClient = useCallback(
    async <T,>(ask: (client: FlowsClient) => Promise<T>): Promise<T> => ask(await flowsClient()),
    [],
  );
  const complain = useCallback(
    (error: unknown) => say({ tone: "error", text: errorText(error), detail: errorDetail(error) }),
    [say],
  );

  const reload = useCallback(async () => {
    try {
      setFlows(await withClient((c) => c.list()));
      setLoadError(null);
    } catch (error) {
      setLoadError(errorText(error));
    }
  }, [withClient]);

  const handleEvent = useCallback(
    (event: FlowEvent) => {
      const runs = forgetOld(applyEvent(liveRef.current.runs, event));
      let waiting = settleWaiting(liveRef.current.waiting, event);
      const asks = waitingFrom(event, runs);
      if (asks) waiting = [...waiting, asks];
      commit({ runs, waiting });
      for (const listener of [...listeners.current]) listener(event);

      const watching = (flowId: string) => viewRef.current === flowView(flowId);
      const open = (flowId: string, label: string) => ({ label, onSelect: () => navigate(flowView(flowId)) });
      if (asks && !watching(asks.flowId)) {
        say({
          tone: "info",
          text:
            asks.request.kind === "approval"
              ? `O fluxo ${asks.flowName} espera sua aprovação.`
              : `O fluxo ${asks.flowName} precisa de uma senha para continuar.`,
          actions: [{ label: "Responder", onSelect: () => navigate("flows") }],
        });
      }
      switch (event.type) {
        case "flows_changed": {
          void reload();
          if (event.change !== "added" || event.created_by !== "chat" || !event.flow_id || event.own) break;
          const id = event.flow_id;
          if (hasUnsavedWork()) {
            say({
              tone: "success",
              text: "Montei um fluxo novo para você. Revise e ligue quando quiser.",
              actions: [open(id, "Revisar")],
            });
          } else {
            navigate(flowView(id));
          }
          break;
        }
        case "flow_disabled":
          void reload();
          say({
            tone: "warning",
            text: `Desliguei o fluxo ${event.name}: ele ${DISABLED_WORDS[event.reason]}.`,
            actions: [open(event.flow_id, "Ver o fluxo")],
          });
          break;
        case "run_refused":
          say({ tone: "error", text: errorText({ code: event.code }), actions: [open(event.flow_id, "Ver o fluxo")] });
          break;
        case "notify": {
          spoke.current.add(event.run_id);
          const tones: readonly string[] = ["info", "success", "celebrate", "warning"];
          say({ tone: tones.includes(event.tone) ? (event.tone as FolioTone) : "info", text: event.message });
          break;
        }
        case "open_panel": {
          const kind = documentKindForPath(event.path);
          if (kind) openDocument({ kind, path: event.path, ...(kind === "pdf" && event.page ? { page: event.page } : {}) });
          break;
        }
        case "run_finished": {
          const run = runs[event.run_id];
          const quiet = spoke.current.delete(event.run_id) || watching(event.flow_id);
          void reload();
          if (run?.test || event.status === "cancelled" || event.status === "interrupted") break;
          const name = run?.name ? ` ${run.name}` : "";
          if (event.status !== "succeeded") {
            if (watching(event.flow_id)) break;
            say({
              tone: "error",
              text: `O fluxo${name} não terminou.`,
              detail: event.error ?? undefined,
              actions: [open(event.flow_id, "Ver o que houve")],
            });
          } else if (!quiet) {
            const files = event.saved_files.length;
            say({
              tone: "success",
              text: `O fluxo${name} terminou${files > 0 ? `: ${count(files, "arquivo salvo", "arquivos salvos")}` : ""}. ✨`,
              actions: [open(event.flow_id, "Ver")],
            });
          }
          break;
        }
      }
    },
    [commit, hasUnsavedWork, navigate, openDocument, reload, say],
  );
  const handleRef = useRef(handleEvent);
  handleRef.current = handleEvent;

  useEffect(() => {
    let stop: (() => void) | undefined;
    let gone = false;
    void withClient(async (client) => {
      const unlisten = await client.onEvent((event) => handleRef.current(event));
      if (gone) return unlisten();
      stop = unlisten;
      const [steps, ready, waiting] = await Promise.all([client.catalogue(), client.templates(), client.waiting()]);
      if (gone) return;
      setCatalogue(indexCatalogue(steps.steps));
      setTemplates(ready);
      const known = new Set(liveRef.current.waiting.map((w) => w.request.pause_id));
      commit({
        ...liveRef.current,
        waiting: [...liveRef.current.waiting, ...waiting.filter((w) => !known.has(w.request.pause_id))],
      });
      await reload();
    }).catch((error) => setLoadError(errorText(error)));
    return () => {
      gone = true;
      stop?.();
    };
  }, [commit, reload, withClient]);

  const preferredAgent = preferences.preferredAgent ?? null;
  useEffect(() => {
    void withClient((c) => c.setDefaultAgent(preferredAgent)).catch(() => {});
  }, [preferredAgent, withClient]);

  const value = useMemo<FlowsValue>(() => {
    const orNull = async <T,>(ask: (client: FlowsClient) => Promise<T>): Promise<T | null> => {
      try {
        return await withClient(ask);
      } catch (error) {
        complain(error);
        return null;
      }
    };
    return {
      catalogue,
      templates,
      flows,
      loadError,
      reload,
      create: async (flow) => {
        const made = await orNull((c) => c.save({ ...flow, id: "", enabled: false }));
        if (made) navigate(flowView(made.flow.id));
      },
      setEnabled: (id, enabled) => orNull((c) => c.setEnabled(id, enabled)),
      remove: async (id) => (await orNull((c) => c.remove(id).then(() => true))) ?? false,
      run: (id, files) => orNull((c) => c.run(id, files)),
      test: (id, files) => orNull((c) => c.test(id, files)),
      cancel: (runId) => void orNull((c) => c.cancel(runId)),
      answer: (runId, pauseId, answer) => withClient((c) => c.answer(runId, pauseId, answer)),
      adoptRuns: (stored) => {
        const missing = stored.filter((run) => !liveRef.current.runs[run.runId]);
        if (missing.length === 0) return;
        const added = Object.fromEntries(missing.map((run) => [run.runId, viewOfRecord(run)]));
        commit({ ...liveRef.current, runs: { ...liveRef.current.runs, ...added } });
      },
      listen: (handler) => {
        listeners.current.add(handler);
        return () => listeners.current.delete(handler);
      },
      withClient,
    };
  }, [catalogue, commit, complain, flows, loadError, navigate, reload, templates, withClient]);

  return (
    <FlowsContext.Provider value={value}>
      <RunsContext.Provider value={live}>{children}</RunsContext.Provider>
    </FlowsContext.Provider>
  );
}

export function useFlows(): FlowsValue {
  const ctx = useContext(FlowsContext);
  if (!ctx) throw new Error("useFlows must be used inside FlowsProvider");
  return ctx;
}

export function useRuns(): RunsValue {
  const ctx = useContext(RunsContext);
  if (!ctx) throw new Error("useRuns must be used inside FlowsProvider");
  return ctx;
}
