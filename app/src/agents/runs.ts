import type { AgentId } from "@/folio/agent-api";
import { basenameOfPath, documentKindForPath } from "@/folio/chat-logic";
import type {
  FlowCommandError,
  FlowEvent,
  FlowRun,
  ItemSummary,
  RunStatus,
  RunTrigger,
} from "@/flows/api";
import { AGENT_WORDS, agentAsSubject, JOB_WORDS, type RuleAgent } from "./rules";

export type RunTone = "working" | "success" | "error" | "quiet";

export interface RunSummary {
  id: string;
  tone: RunTone;
  status: string;
  startedAt: number;
  /** What made it start. */
  why: string;
  files: string[];
  answer: { text: string; agent: AgentId; sessionId: string | null } | null;
  made: { path: string; name: string; kind: "pdf" | "note" }[];
  error: string | null;
}

const STATUS_WORDS: Record<RunStatus, { status: string; tone: RunTone }> = {
  running: { status: "Trabalhando", tone: "working" },
  paused: { status: "Esperando você", tone: "working" },
  succeeded: { status: "Deu certo", tone: "success" },
  failed: { status: "Deu errado", tone: "error" },
  cancelled: { status: "Você parou", tone: "quiet" },
  limit_reached: { status: "Passou do limite", tone: "error" },
  interrupted: { status: "Interrompido", tone: "quiet" },
};

/** `ago` is relative only while that says more than the date. */
export function formatWhen(at: number, now: number = Date.now()): string {
  const minutes = Math.floor(Math.max(0, now - at) / 60_000);
  if (minutes < 1) return "agora";
  if (minutes < 60) return `há ${minutes} min`;
  const date = new Date(at);
  const time = date.toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
  const midnight = new Date(now).setHours(0, 0, 0, 0);
  if (at >= midnight) return `hoje, ${time}`;
  if (at >= new Date(midnight).setDate(new Date(midnight).getDate() - 1)) return `ontem, ${time}`;
  return `${date.toLocaleDateString("pt-BR", { day: "numeric", month: "short" }).replace(".", "")}, ${time}`;
}

function whyWords(trigger: RunTrigger): string {
  switch (trigger.kind) {
    case "event": {
      const job = trigger.tool ? JOB_WORDS[trigger.tool]?.menu : undefined;
      if (trigger.outcome === "failed") return job ? `Falhou: ${job}` : "Uma tarefa falhou";
      return job ? `Terminou: ${job}` : "Uma tarefa terminou";
    }
    case "folder":
      return "Chegou na pasta";
    case "daily":
      return "Hora marcada";
    case "manual":
      return "Você pediu";
    case "test":
      return "Teste";
  }
}

const AI_ERRORS: Record<string, (agent: string) => string> = {
  signed_out: (a) => `${a} está sem login. Entre na sua conta pela aba Agentes.`,
  not_installed: (a) => `Não achei ${a} neste computador. Veja como instalar na aba Agentes.`,
  no_agent: () => "Nenhum agente está pronto. Prepare um na aba Agentes.",
  limit: (a) => `${a} chegou ao limite de uso. Tente mais tarde ou escolha outro agente.`,
  model: (a) => `O modelo configurado em ${a} não está disponível. Confira no terminal ou escolha outro agente.`,
  timeout: (a) => `${a} demorou demais para responder. Tente com menos arquivos ou um pedido menor.`,
  denied: (a) => `${a} tentou fazer algo que não é permitido, e eu não deixei. Tente explicar o pedido de outro jeito.`,
  empty_answer: (a) => `${a} não respondeu nada. Tente explicar melhor o pedido.`,
  failed: (a) => `${a} não conseguiu terminar. Tente de novo daqui a pouco.`,
};

/** The engine's error, in English and with codes, in words that say what to do. */
export function errorInWords(raw: string, agent: string = "O agente"): string {
  const ai = raw.startsWith("AI error: ");
  const code = /^([a-z_]+)(?::|$)/.exec(raw.replace(/^(AI error|file access error): /, ""))?.[1] ?? "";
  if (ai) return (AI_ERRORS[code] ?? AI_ERRORS.failed)(agent);
  if (raw.startsWith("AI call limit reached")) {
    return "Eram arquivos demais para uma vez só. Junte todos em um pedido ou use menos arquivos.";
  }
  if (/^step '.*' (received|produced) \d+ items/.test(raw)) return "Eram arquivos demais para uma vez só.";
  if (/password/.test(raw) || code === "encrypted") {
    return "Um dos PDFs tem senha. Desbloqueie-o antes e tente de novo.";
  }
  switch (code) {
    case "missing":
      return "Não achei mais um dos arquivos. Ele pode ter mudado de lugar.";
    case "write_failed":
      return "Não consegui salvar o resultado. Confira a pasta de destino e o espaço em disco.";
    case "no_destination":
      return "Ainda não sei onde salvar. Escolha a pasta de destino em Integrações.";
    case "unreadable":
    case "not_a_pdf":
      return "Não consegui ler um dos arquivos.";
    case "invalid_flow":
      return "Falta ajustar alguma coisa nesta regra. Edite e salve de novo.";
    default:
      return "Algo saiu errado aqui dentro. Tente de novo.";
  }
}

const REFUSALS: Record<string, string> = {
  not_found: "Não achei mais essa regra. Ela pode ter sido apagada.",
  invalid_flow: "Falta ajustar alguma coisa nesta regra antes de continuar.",
  invalid_args: "Não entendi um dos campos. Confira e tente de novo.",
  busy: "Estou ocupado salvando outra coisa. Tente de novo em um instante.",
  io_error: "Não consegui mexer nos arquivos das regras. Confira o espaço em disco.",
  invalid_store: "O arquivo onde guardo as regras está com defeito, então não mexi nele.",
  other_window: "Há outra janela do Folio aberta, e é ela que cuida das regras. Use aquela janela ou feche-a.",
  needs_files: "Esta regra precisa de um arquivo para testar.",
  invalid_file: "Não consegui usar esse arquivo. Escolha um PDF ou uma nota.",
  too_many_files: "São arquivos demais para uma vez só.",
  unavailable: "As regras não estão disponíveis agora. Feche e abra o Folio de novo.",
};

/** Why a command was refused. `detail` is for the small print, if any. */
export function refusalInWords(error: unknown): { text: string; detail?: string } {
  const { code, detail } =
    error && typeof error === "object" && "code" in error
      ? (error as FlowCommandError)
      : { code: "", detail: error instanceof Error ? error.message : typeof error === "string" ? error : null };
  return {
    text: REFUSALS[code] ?? "Não consegui fazer isso agora. Tente de novo.",
    ...(detail ? { detail } : {}),
  };
}

function madeFiles(paths: readonly string[]): RunSummary["made"] {
  return paths.flatMap((path) => {
    const kind = documentKindForPath(path);
    return kind ? [{ path, name: basenameOfPath(path), kind }] : [];
  });
}

/** `asked` is the agent of the rule: a run that failed early does not name one. */
export function summarizeRun(run: FlowRun, asked: RuleAgent = "default"): RunSummary {
  const last = Object.values(run.answers).filter((a) => a.text.trim()).at(-1);
  const agent = last ? AGENT_WORDS[last.agent] : agentAsSubject(asked);
  const raw = run.error ?? Object.values(run.steps).find((s) => s.error)?.error ?? null;
  const { status, tone } = STATUS_WORDS[run.status];
  return {
    id: run.runId,
    status,
    tone,
    startedAt: run.startedAtMs,
    why: whyWords(run.trigger),
    files: run.trigger.files,
    answer: last ? { text: last.text.trim(), agent: last.agent, sessionId: last.sessionId ?? null } : null,
    made: madeFiles(run.savedFiles),
    error: tone === "error" && raw ? errorInWords(raw, agent) : run.status === "interrupted"
      ? "O Folio fechou antes de terminar."
      : null,
  };
}

/** "artigo.pdf", "artigo.pdf e mais 3". */
export function filesInWords(paths: readonly string[]): string {
  if (paths.length === 0) return "";
  const first = basenameOfPath(paths[0]);
  return paths.length === 1 ? first : `${first} e mais ${paths.length - 1}`;
}

// --- A test, followed by its events: it leaves no history ---

export interface TestRunState {
  runId: string;
  folder: string;
  fileName: string | null;
  status: "waiting" | "working" | "done" | "failed" | "stopped";
  /** The beginning of the answer: events do not carry more. */
  answer: string | null;
  made: RunSummary["made"];
  error: string | null;
}

export function startTest(run: { runId: string; folder: string }, file: string | null): TestRunState {
  return {
    ...run,
    fileName: file ? basenameOfPath(file) : null,
    status: "waiting",
    answer: null,
    made: [],
    error: null,
  };
}

const textOf = (outputs: Record<string, ItemSummary[]>): string | null =>
  Object.values(outputs)
    .flat()
    .filter((item) => item.kind === "text" && item.textPreview?.trim())
    .at(-1)
    ?.textPreview?.trim() ?? null;

export function followTest(test: TestRunState, event: FlowEvent, agent?: string): TestRunState {
  if (!("run_id" in event) || event.run_id !== test.runId) return test;
  switch (event.type) {
    case "run_started":
    case "step_running":
      return test.status === "waiting" ? { ...test, status: "working" } : test;
    case "step_done":
      return { ...test, answer: textOf(event.outputs) ?? test.answer };
    case "run_dropped":
      return { ...test, status: "stopped" };
    case "run_finished": {
      const made = madeFiles(event.saved_files);
      if (event.status === "succeeded") return { ...test, status: "done", made };
      if (event.status === "cancelled" || event.status === "interrupted") return { ...test, status: "stopped", made };
      return { ...test, status: "failed", made, error: errorInWords(event.error ?? "", agent) };
    }
    default:
      return test;
  }
}

export const isTestRunning = (test: TestRunState): boolean =>
  test.status === "waiting" || test.status === "working";
