import type { AgentId } from "@/folio/agent-api";
import { basenameOfPath } from "@/folio/chat-logic";
import type { DisabledReason, Flow, FlowDetails, FlowNode, FlowProblem } from "@/flows/api";

/**
 * A rule is the sentence view of a flow with a trigger and one "Pedir à IA"
 * step. Everything the sentence does not show stays in the flow untouched.
 */

export type RuleWhen =
  | { kind: "event"; tools: string[]; outcome: "done" | "failed"; nameContains: string }
  | { kind: "folder"; path: string }
  | { kind: "daily"; at: string }
  | { kind: "manual" };

export type RuleAgent = "default" | AgentId;

export interface Rule {
  /** Empty until it is saved. */
  id: string;
  name: string;
  enabled: boolean;
  createdBy: "user" | "chat";
  when: RuleWhen;
  agent: RuleAgent;
  /** As the user reads it: `[nome do arquivo]`, never `{{file.name}}`. */
  instruction: string;
  /** One request for each file, or one with all of them. */
  mode: "each" | "all";
}

const ASK_KIND = "ai.ask";
const AGENTS: readonly string[] = ["default", "claude", "codex", "agy"];

// --- Instruction text ---

const VARIABLES: Record<string, string> = {
  "file.name": "nome do arquivo",
  "file.stem": "nome sem o final",
  "file.ext": "final do nome",
  "file.folder": "pasta do arquivo",
  text: "texto",
  date: "data",
  time: "hora",
  year: "ano",
  month: "mês",
  day: "dia",
  count: "quantidade",
  "flow.name": "nome da regra",
};
const VARIABLE_OF_LABEL = new Map(Object.entries(VARIABLES).map(([name, label]) => [label, name]));

export function readableInstruction(stored: string): string {
  return stored.replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (whole, name: string) =>
    VARIABLES[name] ? `[${VARIABLES[name]}]` : whole,
  );
}

export function storedInstruction(readable: string): string {
  return readable.replace(/\[([^[\]]+)\]/g, (whole, label: string) => {
    const name = VARIABLE_OF_LABEL.get(label.trim());
    return name ? `{{${name}}}` : whole;
  });
}

// --- From a flow and back ---

const text = (value: unknown): string => (typeof value === "string" ? value : "");

function whenOf(node: FlowNode): RuleWhen | null {
  const { params } = node;
  switch (node.kind) {
    case "trigger.event":
      return {
        kind: "event",
        tools: Array.isArray(params.tools)
          ? params.tools.filter((t): t is string => typeof t === "string")
          : [],
        outcome: params.outcome === "failed" ? "failed" : "done",
        nameContains: text(params.nameContains),
      };
    case "trigger.folder":
      return { kind: "folder", path: text(params.path) };
    case "trigger.daily":
      return { kind: "daily", at: text(params.at) || "09:00" };
    case "trigger.manual":
      return { kind: "manual" };
    default:
      return null;
  }
}

/** The two steps of a rule, or `null` when the flow has any other shape. */
function ruleNodes(flow: Flow): { trigger: FlowNode; ask: FlowNode } | null {
  if (flow.nodes.length !== 2 || flow.edges.length !== 1) return null;
  const ask = flow.nodes.find((n) => n.kind === ASK_KIND);
  const trigger = flow.nodes.find((n) => n.kind.startsWith("trigger."));
  const [edge] = flow.edges;
  if (!ask || !trigger || edge.from !== trigger.id || edge.to !== ask.id) return null;
  return edge.output === "main" ? { trigger, ask } : null;
}

export function ruleFromFlow(flow: Flow): Rule | null {
  const nodes = ruleNodes(flow);
  const when = nodes && whenOf(nodes.trigger);
  if (!nodes || !when) return null;
  const { params } = nodes.ask;
  const agent = text(params.agent);
  return {
    id: flow.id,
    name: flow.name,
    enabled: flow.enabled,
    createdBy: flow.createdBy,
    when,
    agent: AGENTS.includes(agent) ? (agent as RuleAgent) : "default",
    instruction: readableInstruction(text(params.instruction)),
    mode: params.mode === "all" ? "all" : "each",
  };
}

function whenParams(when: RuleWhen): Record<string, unknown> {
  switch (when.kind) {
    case "event":
      return { tools: when.tools, outcome: when.outcome, nameContains: when.nameContains.trim() };
    case "folder":
      return { path: when.path };
    case "daily":
      return { at: when.at };
    case "manual":
      return {};
  }
}

/** The flow of a rule. `base` is the saved flow being edited, if there is one. */
export function flowFromRule(rule: Rule, base: Flow | null = null): Flow {
  const old = base && ruleNodes(base);
  const triggerKind = `trigger.${rule.when.kind}`;
  const trigger: FlowNode = {
    id: "trigger",
    position: { x: 0, y: 100 },
    onError: "stop",
    retries: 0,
    keep: false,
    ...old?.trigger,
    kind: triggerKind,
    params: whenParams(rule.when),
  };
  // A name given to another kind of start would describe the wrong thing.
  if (old && old.trigger.kind !== triggerKind) delete trigger.name;
  const ask: FlowNode = {
    id: "ask",
    position: { x: 300, y: 100 },
    onError: "stop",
    retries: 1,
    keep: false,
    ...old?.ask,
    kind: ASK_KIND,
    params: {
      ...old?.ask.params,
      instruction: storedInstruction(rule.instruction.trim()),
      agent: rule.agent,
      mode: rule.mode,
    },
  };
  return {
    v: 1,
    enabled: false,
    createdBy: "user",
    ...base,
    id: rule.id,
    name: rule.name.trim() || suggestedName(rule),
    nodes: [trigger, ask],
    edges: [{ from: trigger.id, output: "main", to: ask.id }],
  };
}

export interface RuleEntry {
  rule: Rule;
  details: FlowDetails;
}

/** The flows that read as a sentence, and how many do not. */
export function splitRules(flows: readonly FlowDetails[]): { rules: RuleEntry[]; others: number } {
  const rules = flows.flatMap((details) => {
    const rule = ruleFromFlow(details.flow);
    return rule ? [{ rule, details }] : [];
  });
  return { rules, others: flows.length - rules.length };
}

// --- Words ---

/** Jobs a rule can wait for, in the order of the menu. */
export const JOB_WORDS: Record<string, { menu: string; done: string; failed: string }> = {
  convert: { menu: "Converter em nota", done: "uma nota ficar pronta", failed: "uma conversão falhar" },
  merge: { menu: "Mesclar PDFs", done: "PDFs forem mesclados", failed: "uma mesclagem falhar" },
  split: { menu: "Dividir PDF", done: "um PDF for dividido", failed: "uma divisão falhar" },
  extract_pages: { menu: "Extrair páginas", done: "páginas forem extraídas", failed: "uma extração de páginas falhar" },
  rotate: { menu: "Girar PDF", done: "um PDF for girado", failed: "um giro de páginas falhar" },
  organize: { menu: "Organizar PDF", done: "um PDF for organizado", failed: "uma organização de páginas falhar" },
  watermark: { menu: "Marca d'água", done: "um PDF ganhar marca d'água", failed: "uma marca d'água falhar" },
  number: { menu: "Números de página", done: "um PDF for numerado", failed: "uma numeração falhar" },
  protect: { menu: "Proteger PDF", done: "um PDF for protegido", failed: "uma proteção falhar" },
  unlock: { menu: "Desbloquear PDF", done: "um PDF for desbloqueado", failed: "um desbloqueio falhar" },
};

const joinWords = (words: string[]): string =>
  words.length < 2 ? (words[0] ?? "") : `${words.slice(0, -1).join(", ")} ou ${words.at(-1)}`;

export const folderName = (path: string): string => basenameOfPath(path.replace(/[\\/]+$/, "")) || path;

/** What comes after "Quando", or the whole start of the sentence for a time of day. */
export function whenPhrase(when: RuleWhen): { lead: string; what: string } {
  switch (when.kind) {
    case "event": {
      const outcome = when.outcome;
      const words = when.tools.map((tool) => JOB_WORDS[tool]?.[outcome] ?? "uma tarefa terminar");
      const name = when.nameContains.trim();
      const only = name ? ` com “${name}” no nome` : "";
      if (words.length === 0) {
        return { lead: "Quando", what: `qualquer tarefa ${outcome === "failed" ? "falhar" : "terminar"}${only}` };
      }
      return { lead: "Quando", what: `${joinWords(words)}${only}` };
    }
    case "folder":
      return {
        lead: "Quando",
        what: when.path ? `um PDF chegar em ${folderName(when.path)}` : "um PDF chegar em uma pasta",
      };
    case "daily":
      return { lead: "Todo dia", what: `às ${when.at}` };
    case "manual":
      return { lead: "Quando", what: "eu pedir" };
  }
}

export const AGENT_WORDS: Record<RuleAgent, string> = {
  default: "agente padrão",
  claude: "Claude",
  codex: "Codex",
  agy: "Antigravity",
};

/** The agent at the start of a sentence. */
export const agentAsSubject = (agent: RuleAgent): string =>
  agent === "default" ? "O agente" : AGENT_WORDS[agent];

export function agentPhrase(agent: RuleAgent): string {
  return agent === "default" ? "peça ao" : "peça a";
}

export function ruleSentence(rule: Rule): string {
  const { lead, what } = whenPhrase(rule.when);
  return `${lead} ${what} → ${agentPhrase(rule.agent)} ${AGENT_WORDS[rule.agent]}: ${rule.instruction.trim()}`;
}

/** Flow names go up to 100 characters; this one stays short enough to read. */
export function suggestedName(rule: Rule): string {
  const line = rule.instruction.replace(/\s+/g, " ").trim();
  if (!line) return "Nova regra";
  const first = line.split(/[.!?;:]\s|[.!?;:]$/)[0];
  return first.length <= 48 ? first : `${first.slice(0, 47).trimEnd()}…`;
}

/** Whether a run starts from files, so a test needs one. */
export function startsFromFiles(when: RuleWhen): "pdf" | "any" | null {
  if (when.kind === "folder") return "pdf";
  if (when.kind === "daily") return null;
  return "any";
}

export type RuleField = "when" | "instruction";

/** What is still missing, said next to the field. */
export function missingInRule(rule: Rule): Partial<Record<RuleField, string>> {
  const missing: Partial<Record<RuleField, string>> = {};
  if (rule.when.kind === "folder" && !rule.when.path) missing.when = "Escolha a pasta que eu devo olhar.";
  if (rule.when.kind === "daily" && !/^([01]\d|2[0-3]):[0-5]\d$/.test(rule.when.at)) {
    missing.when = "Escolha um horário.";
  }
  if (!rule.instruction.trim()) missing.instruction = "Escreva o que a IA deve fazer.";
  return missing;
}

/** What the engine found wrong, said next to the field it is about. */
export function problemInWords(problem: FlowProblem): { field: RuleField | "name" | null; text: string } {
  const { code, field } = problem;
  if (code === "flow_name_too_long") return { field: "name", text: "Esse nome está longo demais." };
  if (code === "invalid_flow_name") return { field: "name", text: "Esse nome tem algo que não dá para usar." };
  if (code === "invalid_template" || code === "unknown_template_var") {
    return { field: "instruction", text: "Tire as chaves { } do pedido: elas têm um uso especial aqui." };
  }
  if (field === "instruction") {
    return {
      field: "instruction",
      text: code === "param_too_long" ? "O pedido está longo demais." : "Escreva o que a IA deve fazer.",
    };
  }
  if (field === "path") return { field: "when", text: "Escolha outra pasta: essa não dá para usar." };
  if (field === "at") return { field: "when", text: "Escolha um horário." };
  if (field === "nameContains") return { field: "when", text: "O trecho do nome está longo demais." };
  return { field: null, text: "Falta ajustar alguma coisa nesta regra." };
}

/** Why a rule that was on is off now. */
export const DISABLED_WORDS: Record<DisabledReason, string> = {
  too_many_runs:
    "Desliguei esta regra porque ela começou mais de 20 vezes em uma hora. Confira se é isso mesmo antes de ligar de novo.",
  failures:
    "Desliguei esta regra porque ela deu errado 3 vezes seguidas. Veja o motivo nas últimas vezes e ligue de novo.",
  invalid: "Desliguei esta regra porque falta ajustar alguma coisa nela. Edite, salve e ligue de novo.",
};

export function sameRule(a: Rule, b: Rule): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

// --- Starting points ---

export function blankRule(): Rule {
  return {
    id: "",
    name: "",
    enabled: false,
    createdBy: "user",
    when: { kind: "event", tools: ["convert"], outcome: "done", nameContains: "" },
    agent: "default",
    instruction: "",
    mode: "all",
  };
}

export interface RuleExample {
  emoji: string;
  title: string;
  description: string;
  rule: Rule;
}

export const RULE_EXAMPLES: readonly RuleExample[] = [
  {
    emoji: "📝",
    title: "Resumir cada nota nova",
    description: "Converteu um PDF? A IA guarda um resumo em outra nota.",
    rule: {
      ...blankRule(),
      name: "Resumir cada nota nova",
      instruction:
        "Resuma cada nota em até cinco tópicos, com as ideias principais, e guarde cada resumo em uma nota nova.",
    },
  },
  {
    emoji: "🔢",
    title: "Numerar PDFs mesclados",
    description: "Mesclou? A IA faz uma cópia com números de página.",
    rule: {
      ...blankRule(),
      name: "Numerar PDFs mesclados",
      when: { kind: "event", tools: ["merge"], outcome: "done", nameContains: "" },
      instruction: "Faça uma cópia do PDF com números de página no canto inferior direito, no formato 1 de 10.",
    },
  },
  {
    emoji: "🩹",
    title: "Explicar o que deu errado",
    description: "Uma tarefa falhou? A IA explica e sugere uma saída.",
    rule: {
      ...blankRule(),
      name: "Explicar o que deu errado",
      when: { kind: "event", tools: [], outcome: "failed", nameContains: "" },
      instruction: "Explique em poucas linhas por que a tarefa falhou com esses arquivos e sugira como resolver.",
    },
  },
];
