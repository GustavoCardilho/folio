import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type {
  Flow,
  FlowDetails,
  FlowNotice,
  FlowTemplate,
  PauseAnswer,
  StepSpec,
  StoredRun,
  TestRun,
  ValidationProblem,
  WaitingRun,
} from "./types";

/** Rejection of every command: `code` is worded by `errorText`. */
export interface FlowCommandError {
  code: string;
  detail: string | null;
  problems?: ValidationProblem[];
}

/** Everything the flow pages ask of the app. */
export interface FlowsClient {
  catalogue(): Promise<StepSpec[]>;
  templates(): Promise<FlowTemplate[]>;
  list(): Promise<FlowDetails[]>;
  get(id: string): Promise<FlowDetails>;
  validate(flow: Flow): Promise<ValidationProblem[]>;
  /** A flow with an empty id is new. Never turns a flow on. */
  save(flow: Flow): Promise<FlowDetails>;
  remove(id: string): Promise<void>;
  setEnabled(id: string, enabled: boolean): Promise<FlowDetails>;
  run(id: string, files: string[]): Promise<string>;
  test(id: string, files: string[]): Promise<TestRun>;
  openTestFolder(folder: string): Promise<void>;
  cancel(runId: string): Promise<boolean>;
  /** The only call that ever carries a password. */
  answer(runId: string, pauseId: string, answer: PauseAnswer): Promise<void>;
  waiting(): Promise<WaitingRun[]>;
  /** Newest first, with those going on. */
  runs(id: string): Promise<StoredRun[]>;
  /** The agent of steps set to "a que você já usa no chat". */
  setDefaultAgent(agent: string | null): Promise<void>;
  onNotice(handler: (notice: FlowNotice) => void): Promise<() => void>;
}

export const tauriClient: FlowsClient = {
  catalogue: async () => (await invoke<{ steps: StepSpec[] }>("flow_catalogue")).steps,
  templates: () => invoke("flow_templates"),
  list: () => invoke("flow_list"),
  get: (id) => invoke("flow_get", { id }),
  validate: (flow) => invoke("flow_validate", { flow }),
  save: (flow) => invoke("flow_save", { flow }),
  remove: (id) => invoke("flow_remove", { id }),
  setEnabled: (id, enabled) => invoke("flow_enable", { id, enabled }),
  run: (id, files) => invoke("flow_run", { id, files }),
  test: (id, files) => invoke("flow_test", { id, files }),
  openTestFolder: (folder) => invoke("flow_open_test_folder", { folder }),
  cancel: (runId) => invoke("flow_cancel", { runId }),
  answer: (runId, pauseId, answer) => invoke("flow_answer", { runId, pauseId, answer }),
  waiting: () => invoke("flow_waiting"),
  runs: (id) => invoke("flow_runs", { id }),
  setDefaultAgent: (agent) => invoke("flow_set_default_agent", { agent }),
  onNotice: (handler) => listen<FlowNotice>("flow-event", (event) => handler(event.payload)),
};

let client: Promise<FlowsClient> | null = null;

/** The app's own client, or a pretend one when the page is open in a browser. */
export function flowsClient(): Promise<FlowsClient> {
  client ??=
    import.meta.env?.DEV && !("__TAURI_INTERNALS__" in window)
      ? import("./dev/fake-client").then((m) => m.createFakeClient())
      : Promise.resolve(tauriClient);
  return client;
}

const ERROR_WORDS: Record<string, string> = {
  not_found: "Esse fluxo não existe mais.",
  invalid_flow: "Falta arrumar alguma coisa neste fluxo antes.",
  busy: "Outra janela do Folio está mexendo nos fluxos. Tente de novo.",
  io_error: "Não consegui mexer nos arquivos dos fluxos.",
  invalid_store: "Não consegui ler seus fluxos. O arquivo deles está com defeito.",
  other_window: "Os fluxos estão rodando em outra janela do Folio. Use aquela.",
  too_many_files: "São arquivos demais de uma vez. Cabem até 2000.",
  invalid_file: "Um dos arquivos não é PDF nem nota, ou não existe mais.",
  needs_files: "Este fluxo precisa de pelo menos um arquivo.",
  not_enabled: "Ligue o fluxo antes.",
  password_too_short: "A senha precisa de pelo menos 4 caracteres.",
  not_waiting: "Esta rodada não está mais esperando.",
  unavailable: "Os fluxos não estão disponíveis agora. Feche e abra o Folio.",
};

export function errorCode(error: unknown): string {
  return typeof error === "object" && error !== null && "code" in error ? String(error.code) : "";
}

export function errorText(error: unknown): string {
  return ERROR_WORDS[errorCode(error)] ?? "Algo não deu certo com os fluxos. Tente de novo.";
}

/** Technical words for the small print, when there are any. */
export function errorDetail(error: unknown): string | undefined {
  if (typeof error === "string") return error;
  if (typeof error !== "object" || error === null) return undefined;
  if ("detail" in error && typeof error.detail === "string") return error.detail;
  return error instanceof Error ? error.message : undefined;
}
