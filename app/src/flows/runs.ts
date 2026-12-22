import type {
  FlowEdge,
  FlowNotice,
  ItemSummary,
  RunRecord,
  RunStatus,
  StepRecord,
  StepStatus,
  WaitingRun,
} from "./types";

/**
 * Runs as the canvas shows them. A run going on is built from its events into
 * the same record that history keeps, so both are drawn by the same code.
 */
export interface RunView {
  record: RunRecord;
  name: string;
  test: boolean;
  /** In line, not started yet. */
  queued: boolean;
  progress: Record<string, { done: number; total: number }>;
}

export type RunMap = Readonly<Record<string, RunView>>;

export function isActive(status: RunStatus): boolean {
  return status === "running" || status === "paused";
}

export function viewOfRecord(record: RunRecord, name = ""): RunView {
  return { record, name, test: false, queued: false, progress: {} };
}

function newView(runId: string, flowId: string, at: number): RunView {
  return viewOfRecord({
    runId,
    flowId,
    origin: "app",
    status: "running",
    startedAtMs: at,
    aiCalls: 0,
    steps: {},
    savedFiles: [],
  });
}

function patchStepRecord(view: RunView, nodeId: string, patch: Partial<StepRecord>): RunView {
  const old: StepRecord = view.record.steps[nodeId] ?? {
    nodeId,
    status: "waiting",
    inputs: [],
    outputs: {},
    errorCount: 0,
    retriesUsed: 0,
  };
  const steps = { ...view.record.steps, [nodeId]: { ...old, ...patch } };
  const waiting = Object.values(steps).some((s) => s.status === "needs_approval" || s.status === "needs_password");
  return { ...view, record: { ...view.record, status: waiting ? "paused" : "running", steps } };
}

/** Results inside the run's own folder are gone at the end; their copies stay. */
function withCopies(items: ItemSummary[], saved: Record<string, string>): ItemSummary[] {
  return items.map((item) => (item.file && saved[item.file] ? { ...item, file: saved[item.file] } : item));
}

export function applyNotice(runs: RunMap, notice: FlowNotice, now = Date.now()): RunMap {
  if (notice.type === "run_queued") {
    const view = newView(notice.run_id, notice.flow_id, now);
    return { ...runs, [notice.run_id]: { ...view, name: notice.name, test: notice.test, queued: true } };
  }
  if (notice.type === "run_dropped") {
    const { [notice.run_id]: gone, ...rest } = runs;
    return gone ? rest : runs;
  }
  if (notice.type === "run_started") {
    const known = runs[notice.run_id] ?? newView(notice.run_id, notice.flow_id, notice.at_ms);
    return {
      ...runs,
      [notice.run_id]: { ...known, queued: false, record: { ...known.record, startedAtMs: notice.at_ms } },
    };
  }
  if (!("run_id" in notice)) return runs;
  const view = runs[notice.run_id];
  // The page opened in the middle of this run: `flow_runs` tells about it.
  if (!view) return runs;
  const next = applyToRun(view, notice);
  return next === view ? runs : { ...runs, [notice.run_id]: next };
}

function applyToRun(view: RunView, notice: FlowNotice): RunView {
  switch (notice.type) {
    case "step_waiting":
      return patchStepRecord(view, notice.node_id, { status: "waiting" });
    case "step_running": {
      const { done, total } = notice;
      const next = patchStepRecord(view, notice.node_id, { status: "running" });
      return { ...next, progress: { ...view.progress, [notice.node_id]: { done, total } } };
    }
    case "step_needs_approval":
      return patchStepRecord(view, notice.node_id, { status: "needs_approval", inputs: notice.items });
    case "step_needs_password":
      return patchStepRecord(view, notice.node_id, { status: "needs_password" });
    case "step_done": {
      const saved = notice.saved ?? {};
      return patchStepRecord(view, notice.node_id, {
        status: "done",
        inputs: withCopies(notice.inputs, saved),
        outputs: Object.fromEntries(
          Object.entries(notice.outputs).map(([port, items]) => [port, withCopies(items, saved)]),
        ),
        errorCount: notice.error_count,
      });
    }
    case "step_skipped":
      return patchStepRecord(view, notice.node_id, { status: "skipped" });
    case "step_failed":
      return patchStepRecord(view, notice.node_id, { status: "failed", error: notice.error });
    case "run_finished": {
      const steps = Object.fromEntries(
        Object.entries(view.record.steps).map(([id, step]) => [
          id,
          ["running", "needs_approval", "needs_password"].includes(step.status)
            ? { ...step, status: "cancelled" as StepStatus }
            : step,
        ]),
      );
      return {
        ...view,
        queued: false,
        record: {
          ...view.record,
          steps,
          status: notice.status,
          finishedAtMs: notice.at_ms,
          savedFiles: notice.saved_files,
          error: notice.error ?? undefined,
        },
      };
    }
    default:
      return view;
  }
}

/** Finished runs the page no longer needs, so a day of runs does not pile up. */
export function forgetOld(runs: RunMap, keep = 30): RunMap {
  const done = Object.values(runs).filter((r) => !r.queued && !isActive(r.record.status));
  if (done.length <= keep) return runs;
  const old = new Set(
    done
      .sort((a, b) => b.record.startedAtMs - a.record.startedAtMs)
      .slice(keep)
      .map((r) => r.record.runId),
  );
  return Object.fromEntries(Object.entries(runs).filter(([id]) => !old.has(id)));
}

/** How many items went through a line, or `null` before its step ended. */
export function edgeCount(record: RunRecord, edge: FlowEdge): number | null {
  const step = record.steps[edge.from];
  if (!step || step.status !== "done") return null;
  return step.outputs[edge.output]?.length ?? 0;
}

/** Steps already settled, for "3 de 8". */
export function runProgress(record: RunRecord, nodeIds: readonly string[]): { done: number; total: number } {
  const settled = nodeIds.filter((id) =>
    ["done", "skipped", "failed", "cancelled"].includes(record.steps[id]?.status ?? ""),
  );
  return { done: settled.length, total: nodeIds.length };
}

/** The flow was edited after the run, so parts of it have no place to show. */
export function changedSince(record: RunRecord, nodeIds: readonly string[]): boolean {
  const now = new Set(nodeIds);
  return Object.keys(record.steps).some((id) => !now.has(id));
}

export function waitingFrom(notice: FlowNotice, runs: RunMap): WaitingRun | null {
  if (notice.type !== "step_needs_approval" && notice.type !== "step_needs_password") return null;
  const view = runs[notice.run_id];
  if (!view) return null;
  const { run_id, node_id, pause_id } = notice;
  const base = { flowId: view.record.flowId, flowName: view.name, test: view.test };
  return notice.type === "step_needs_approval"
    ? { ...base, request: { kind: "approval", run_id, node_id, pause_id, message: notice.message, items: notice.items } }
    : {
        ...base,
        request: { kind: "password", run_id, node_id, pause_id, password_kind: notice.password_kind, file: notice.file },
      };
}

/** A pause is over as soon as its step says anything else. */
export function settleWaiting(waiting: WaitingRun[], notice: FlowNotice): WaitingRun[] {
  if (!("run_id" in notice)) return waiting;
  const next = waiting.filter(({ request }) => {
    if (request.run_id !== notice.run_id) return true;
    if (notice.type === "run_finished" || notice.type === "run_dropped") return false;
    return !("node_id" in notice && notice.node_id === request.node_id);
  });
  return next.length === waiting.length ? waiting : next;
}

export function relativeTime(at: number, now = Date.now()): string {
  const minutes = Math.round((now - at) / 60_000);
  if (minutes < 1) return "agora há pouco";
  if (minutes < 60) return `há ${minutes} min`;
  const time = new Date(at).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
  const days = Math.round((startOfDay(now) - startOfDay(at)) / 86_400_000);
  if (days === 0) return `hoje às ${time}`;
  if (days === 1) return `ontem às ${time}`;
  return `${new Date(at).toLocaleDateString("pt-BR", { day: "numeric", month: "short" })} às ${time}`;
}

const startOfDay = (at: number): number => new Date(at).setHours(0, 0, 0, 0);
