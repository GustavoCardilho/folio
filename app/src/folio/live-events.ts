import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { basenameOfPath } from "./chat-logic";

export const LIVE_EVENTS_EVENT = "live-events";

export type JobOrigin = "app" | "cli" | "chat" | "automation";
export type JobPhase = "started" | "progress" | "done" | "failed";

export interface LiveJobEvent {
  v: number;
  run: string;
  at: number;
  type: "job";
  origin: JobOrigin;
  tool: string;
  phase: JobPhase;
  inputs: string[];
  outputs: string[];
  done: number;
  total: number;
  message: string | null;
}

export interface LiveOpenEvent {
  v: number;
  run: string;
  at: number;
  type: "open";
  path: string;
  page?: number | null;
}

export interface LiveShowEvent {
  v: number;
  run: string;
  at: number;
  type: "show";
  tool: string;
  files: string[];
}

export interface LiveAutomationsEvent {
  v: number;
  run: string;
  at: number;
  type: "automations";
}

export type LiveEvent =
  | LiveJobEvent
  | LiveOpenEvent
  | LiveShowEvent
  | LiveAutomationsEvent;

export interface LiveJobState {
  run: string;
  origin: JobOrigin;
  tool: string;
  phase: JobPhase;
  inputs: string[];
  outputs: string[];
  done: number;
  total: number;
  message: string | null;
  startedAt: number;
  updatedAt: number;
}

export interface LiveRefreshPlan {
  notes: boolean;
  pdfs: string[];
  converterJob: boolean;
  chatOutputs: string[];
}

export interface LiveJobDescription {
  title: string;
  subtitle?: string;
  originLabel: string;
  tone: "progress" | "success" | "error";
  primaryOutput?: { path: string; kind: "pdf" | "note" };
}

const MAX_LIVE_CARDS = 6;

export async function onLiveEvents(
  handler: (events: LiveEvent[]) => void,
): Promise<UnlistenFn> {
  return listen<LiveEvent[] | LiveEvent>(LIVE_EVENTS_EVENT, (ev) => {
    const payload = ev.payload;
    handler(Array.isArray(payload) ? payload : [payload]);
  });
}

export function liveDocumentKind(path: string): "pdf" | "note" | null {
  const lower = path.trim().toLowerCase();
  if (lower.endsWith(".pdf")) return "pdf";
  if (lower.endsWith(".md") || lower.endsWith(".markdown")) return "note";
  return null;
}

/**
 * Update the list of active/recent live job cards (one card per `run`).
 * App-origin jobs (`origin === "app"`) are skipped here so jobs started
 * inside the UI are never announced twice.
 */
export function applyLiveJobEvent(
  jobs: readonly LiveJobState[],
  event: LiveJobEvent,
): LiveJobState[] {
  if (event.origin === "app") return [...jobs];

  const idx = jobs.findIndex((j) => j.run === event.run);
  const next: LiveJobState =
    idx >= 0
      ? {
          ...jobs[idx],
          origin: event.origin,
          tool: event.tool,
          phase: event.phase,
          inputs: event.inputs.length > 0 ? event.inputs : jobs[idx].inputs,
          outputs: event.outputs.length > 0 ? event.outputs : jobs[idx].outputs,
          done: event.done,
          total: event.total > 0 ? event.total : jobs[idx].total,
          message: event.message ?? jobs[idx].message,
          updatedAt: event.at || Date.now(),
        }
      : {
          run: event.run,
          origin: event.origin,
          tool: event.tool,
          phase: event.phase,
          inputs: [...event.inputs],
          outputs: [...event.outputs],
          done: event.done,
          total: event.total,
          message: event.message,
          startedAt: event.at || Date.now(),
          updatedAt: event.at || Date.now(),
        };

  if (idx >= 0) {
    const copy = [...jobs];
    copy[idx] = next;
    return copy;
  }

  const combined = [...jobs, next];
  if (combined.length <= MAX_LIVE_CARDS) return combined;

  // Prefer keeping running jobs when pruning old finished ones.
  const active = combined.filter((j) => j.phase === "started" || j.phase === "progress");
  const settled = combined.filter((j) => j.phase === "done" || j.phase === "failed");
  const keepSettled = Math.max(0, MAX_LIVE_CARDS - active.length);
  return [...settled.slice(-keepSettled), ...active].slice(-MAX_LIVE_CARDS);
}

/** Decide which app surfaces must refresh after a live event arrives. */
export function shouldRefreshFromLiveEvent(event: LiveEvent): LiveRefreshPlan {
  if (event.type !== "job") {
    return { notes: false, pdfs: [], converterJob: false, chatOutputs: [] };
  }

  const isDone = event.phase === "done";
  const pdfs: string[] = [];
  let hasNoteOutput = false;
  if (isDone) {
    for (const output of event.outputs) {
      const kind = liveDocumentKind(output);
      if (kind === "pdf") pdfs.push(output);
      else if (kind === "note") hasNoteOutput = true;
    }
  }

  const notes =
    isDone && (event.tool === "convert" || event.tool === "note" || hasNoteOutput);
  const converterJob = event.origin !== "app" && event.tool === "convert";
  const chatOutputs =
    isDone && event.origin === "chat"
      ? event.outputs.filter((p) => liveDocumentKind(p) !== null)
      : [];

  return { notes, pdfs, converterJob, chatOutputs };
}

/**
 * Never discard unsaved work on the current page when an `open` or `show`
 * live event arrives: offer it via Folio instead.
 */
export function resolveLiveAction(
  _event: LiveOpenEvent | LiveShowEvent,
  hasUnsavedWork: boolean,
): "execute" | "offer" {
  return hasUnsavedWork ? "offer" : "execute";
}

const RUNNING_TITLES: Record<string, string> = {
  convert: "Convertendo para nota…",
  merge: "Mesclando PDFs…",
  split: "Dividindo PDF…",
  rotate: "Girando páginas…",
  organize: "Organizando páginas…",
  watermark: "Colocando marca d'água…",
  number: "Numerando páginas…",
  protect: "Protegendo PDF…",
  unlock: "Desbloqueando PDF…",
  note: "Salvando nota…",
};

const DONE_TITLES: Record<string, (count: number) => string> = {
  convert: (n) => (n === 1 ? "Pronto! Nota criada ✨" : `Pronto! ${n} notas criadas ✨`),
  merge: () => "Pronto! PDF mesclado ✨",
  split: (n) => (n === 1 ? "Pronto! 1 PDF separado ✨" : `Pronto! ${n} PDFs criados ✨`),
  rotate: () => "Pronto! Páginas giradas ✨",
  organize: () => "Pronto! Páginas organizadas ✨",
  watermark: () => "Pronto! Marca d'água aplicada ✨",
  number: () => "Pronto! Páginas numeradas ✨",
  protect: () => "Pronto! PDF protegido ✨",
  unlock: () => "Pronto! Cópia desbloqueada salva ✨",
  note: () => "Pronto! Nota salva ✨",
};

const FAILED_TITLES: Record<string, string> = {
  convert: "Não consegui converter o PDF.",
  merge: "Não consegui mesclar os PDFs.",
  split: "Não consegui dividir o PDF.",
  rotate: "Não consegui girar as páginas.",
  organize: "Não consegui organizar o PDF.",
  watermark: "Não consegui colocar a marca d'água.",
  number: "Não consegui numerar as páginas.",
  protect: "Não consegui proteger o PDF.",
  unlock: "Não consegui desbloquear o PDF.",
  note: "Não consegui salvar a nota.",
};

const ORIGIN_LABELS: Record<JobOrigin, string> = {
  app: "Folio",
  cli: "terminal",
  chat: "chat",
  automation: "gatilho",
};

export function describeLiveJob(job: LiveJobState): LiveJobDescription {
  const originLabel = ORIGIN_LABELS[job.origin] ?? "terminal";
  const firstOutput = job.outputs.find((p) => liveDocumentKind(p) !== null);
  const primaryOutput = firstOutput
    ? { path: firstOutput, kind: liveDocumentKind(firstOutput)! }
    : undefined;

  if (job.phase === "started" || job.phase === "progress") {
    const title = RUNNING_TITLES[job.tool] ?? "Trabalhando no PDF…";
    const subtitle =
      job.message ||
      (job.inputs.length === 1
        ? basenameOfPath(job.inputs[0])
        : job.inputs.length > 1
          ? `${job.inputs.length} arquivos`
          : undefined);
    return { title, subtitle, originLabel, tone: "progress" };
  }

  if (job.phase === "done") {
    const count = job.outputs.length || job.done || 1;
    const title = (DONE_TITLES[job.tool] ?? (() => "Pronto! ✨"))(count);
    const subtitle =
      job.message ||
      (job.outputs.length === 1
        ? basenameOfPath(job.outputs[0])
        : job.outputs.length > 1
          ? `${basenameOfPath(job.outputs[0])} e mais ${job.outputs.length - 1}`
          : undefined);
    return { title, subtitle, originLabel, tone: "success", primaryOutput };
  }

  return {
    title: FAILED_TITLES[job.tool] ?? "Algo deu errado nessa tarefa.",
    subtitle: job.message || undefined,
    originLabel,
    tone: "error",
  };
}
