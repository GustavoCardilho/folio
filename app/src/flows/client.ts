import * as api from "./api";

/** The flow commands, so a pretend app can take their place in a browser. */
export interface FlowsClient {
  catalogue: typeof api.flowCatalogue;
  templates: typeof api.flowTemplates;
  list: typeof api.flowList;
  get: typeof api.flowGet;
  validate: typeof api.flowValidate;
  save: typeof api.flowSave;
  remove: typeof api.flowRemove;
  setEnabled: typeof api.flowEnable;
  run: typeof api.flowRun;
  test: typeof api.flowTest;
  openTestFolder: typeof api.flowOpenTestFolder;
  cancel: typeof api.flowCancel;
  /** The only call that ever carries a password. */
  answer: typeof api.flowAnswer;
  waiting: typeof api.flowWaiting;
  runs: typeof api.flowRuns;
  setDefaultAgent: typeof api.flowSetDefaultAgent;
  onEvent: typeof api.onFlowEvent;
}

const tauriClient: FlowsClient = {
  catalogue: api.flowCatalogue,
  templates: api.flowTemplates,
  list: api.flowList,
  get: api.flowGet,
  validate: api.flowValidate,
  save: api.flowSave,
  remove: api.flowRemove,
  setEnabled: api.flowEnable,
  run: api.flowRun,
  test: api.flowTest,
  openTestFolder: api.flowOpenTestFolder,
  cancel: api.flowCancel,
  answer: api.flowAnswer,
  waiting: api.flowWaiting,
  runs: api.flowRuns,
  setDefaultAgent: api.flowSetDefaultAgent,
  onEvent: api.onFlowEvent,
};

let client: Promise<FlowsClient> | null = null;

/** The app's own client, or a pretend one when the page is open in a browser. */
export function flowsClient(): Promise<FlowsClient> {
  client ??=
    import.meta.env?.DEV && (!("__TAURI_INTERNALS__" in window) || location.search.includes("flows="))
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
  invalid_args: "Alguma coisa neste fluxo não dá para guardar.",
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
