import type { Refusal } from "./graph";
import type { FlowNode, ItemKind, Params, RunStatus, StepGroup, StepStatus } from "./types";

/**
 * Every word the flow pages use for what comes from the catalogue: steps, their
 * settings, ways out and problems. `wording.test.ts` fails when the catalogue
 * has something with no words here, so nobody ever reads a raw name.
 */

export interface ParamWords {
  label: string;
  hint?: string;
  placeholder?: string;
  unit?: string;
  /** Words for each value of a choice. */
  options?: Record<string, string>;
  /** Shown under "Mais opções". */
  advanced?: boolean;
}

export interface StepWords {
  title: string;
  /** One line in the list of steps. */
  hint: string;
  /** More words people may search for. */
  search?: string;
  params: Record<string, ParamWords>;
  /** Names of the ways out. A single way out is not named on the card. */
  outputs: Record<string, string>;
  /** What the step does with the settings it has. May hold `{{variables}}`. */
  sentence: (params: Params) => string;
}

export const GROUP_WORDS: Record<StepGroup, { title: string; hint: string }> = {
  trigger: { title: "Quando", hint: "O que faz o fluxo começar" },
  pdf: { title: "PDF", hint: "O que fazer com os arquivos" },
  ai: { title: "IA", hint: "Peça ou pergunte à sua IA" },
  logic: { title: "Lógica", hint: "Escolha caminhos e faça pausas" },
  output: { title: "Saída", hint: "Onde o resultado vai parar" },
};

export const KIND_WORDS: Record<ItemKind, { one: string; many: string }> = {
  pdf: { one: "PDF", many: "PDFs" },
  note: { one: "nota", many: "notas" },
  text: { one: "texto", many: "textos" },
};

const TOOL_OPTIONS: Record<string, string> = {
  convert: "Converter em nota",
  merge: "Mesclar",
  split: "Dividir",
  extract_pages: "Extrair páginas",
  rotate: "Girar",
  organize: "Organizar",
  watermark: "Marca d'água",
  number: "Números de página",
  protect: "Proteger",
  unlock: "Desbloquear",
};

const DONE_SENTENCES: Record<string, string> = {
  convert: "uma nota ficar pronta",
  merge: "PDFs forem mesclados",
  split: "um PDF for dividido",
  extract_pages: "páginas forem extraídas",
  rotate: "um PDF for girado",
  organize: "um PDF for organizado",
  watermark: "um PDF ganhar marca d'água",
  number: "um PDF for numerado",
  protect: "um PDF for protegido",
  unlock: "um PDF for desbloqueado",
};

const POSITIONS: Record<string, string> = {
  "top-left": "No alto, à esquerda",
  "top-center": "No alto, no centro",
  "top-right": "No alto, à direita",
  "middle-left": "No meio, à esquerda",
  center: "No centro da página",
  "middle-right": "No meio, à direita",
  "bottom-left": "Embaixo, à esquerda",
  "bottom-center": "Embaixo, no centro",
  "bottom-right": "Embaixo, à direita",
  tiled: "Repetida na página toda",
};

const AGENT_OPTIONS: Record<string, string> = {
  default: "A que você já usa no chat",
  claude: "Claude",
  codex: "Codex",
  agy: "Antigravity",
};

const PAGES_HINT = "Em branco, vale para todas. Exemplo: 1-3, 5, 8-";

const text = (params: Params, name: string): string => {
  const value = params[name];
  return typeof value === "string" ? value.trim() : typeof value === "number" ? String(value) : "";
};
const list = (params: Params, name: string): string[] => {
  const value = params[name];
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : [];
};
const labels = (params: Params, name: string): string[] => {
  const value = params[name];
  if (!Array.isArray(value)) return [];
  return value.flatMap((v: { label?: unknown } | null) =>
    typeof v?.label === "string" && v.label.trim() ? [v.label.trim()] : [],
  );
};
const short = (value: string, max = 90): string => {
  const line = value.replace(/\s+/g, " ").trim();
  if (line.length <= max) return line;
  const cut = line.slice(0, max);
  // Never cut a piece of information in half.
  const open = cut.lastIndexOf("{{");
  return `${(open > cut.lastIndexOf("}}") ? cut.slice(0, open) : cut).trimEnd()}…`;
};
const joinWords = (words: string[], last = "ou"): string =>
  words.length < 2 ? (words[0] ?? "") : `${words.slice(0, -1).join(", ")} ${last} ${words.at(-1)}`;
export const folderName = (path: string): string => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
const onPages = (params: Params): string => (text(params, "pages") ? ` (páginas ${text(params, "pages")})` : "");
const lowerFirst = (value: string): string => value.charAt(0).toLowerCase() + value.slice(1);

export function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes)) return "";
  const mb = bytes / 1_000_000;
  const number = new Intl.NumberFormat("pt-BR", { maximumFractionDigits: 2 });
  return mb >= 0.1 ? `${number.format(mb)} MB` : `${number.format(bytes / 1000)} KB`;
}

const IF_SUBJECT: Record<string, string> = {
  name: "o nome",
  type: "o tipo",
  pages: "o número de páginas",
  size: "o tamanho",
  text: "o texto",
};
const IF_OPERATOR: Record<string, string> = {
  contains: "contém",
  not_contains: "não contém",
  starts_with: "começa com",
  ends_with: "termina com",
  equals: "é igual a",
  not_equals: "é diferente de",
  gt: "é maior que",
  gte: "é pelo menos",
  lt: "é menor que",
  lte: "é no máximo",
};

export const STEP_WORDS: Record<string, StepWords> = {
  "trigger.event": {
    title: "Quando uma tarefa terminar",
    hint: "Começa depois de converter, mesclar, dividir…",
    search: "evento falhar acabar pronto",
    params: {
      tools: { label: "Qual tarefa", hint: "Sem escolher nenhuma, vale para todas.", options: TOOL_OPTIONS },
      outcome: {
        label: "Quando ela",
        options: { done: "Der certo", failed: "Der errado" },
      },
      nameContains: {
        label: "Só arquivos com este nome",
        hint: "Uma parte do nome já basta. Em branco, vale para todos.",
        placeholder: "relatório",
      },
    },
    outputs: { main: "Arquivos da tarefa" },
    sentence: (p) => {
      const tools = list(p, "tools");
      const name = text(p, "nameContains");
      const only = name ? `, com “${name}” no nome` : "";
      if (text(p, "outcome") === "failed") {
        const which = joinWords(tools.map((t) => lowerFirst(TOOL_OPTIONS[t] ?? "tarefa")));
        return which ? `Quando não der certo: ${which}${only}` : `Quando qualquer tarefa der errado${only}`;
      }
      const which = tools.length > 2 ? "" : joinWords(tools.map((t) => DONE_SENTENCES[t] ?? "uma tarefa terminar"));
      if (which) return `Quando ${which}${only}`;
      return tools.length > 2 ? `Quando uma de ${tools.length} tarefas terminar${only}` : `Quando qualquer tarefa terminar${only}`;
    },
  },
  "trigger.folder": {
    title: "Quando chegar um PDF",
    hint: "Fica de olho em uma pasta",
    search: "pasta downloads novo arquivo",
    params: {
      path: { label: "Pasta", hint: "Só valem os PDFs que chegarem depois de ligar o fluxo.", placeholder: "Escolha a pasta" },
    },
    outputs: { main: "PDFs novos" },
    sentence: (p) =>
      text(p, "path") ? `Quando um PDF chegar em ${folderName(text(p, "path"))}` : "Escolha a pasta para ficar de olho",
  },
  "trigger.daily": {
    title: "Todo dia, na mesma hora",
    hint: "Começa em um horário marcado",
    search: "horário diário agenda relógio",
    params: { at: { label: "Horário", hint: "Com o Folio aberto. Se passar da hora, roda ao abrir." } },
    outputs: { main: "Início" },
    sentence: (p) => `Todo dia às ${text(p, "at") || "…"}`,
  },
  "trigger.manual": {
    title: "Quando eu pedir",
    hint: "Você escolhe os arquivos e manda rodar",
    search: "manual botão rodar agora",
    params: {},
    outputs: { main: "Arquivos escolhidos" },
    sentence: () => "Quando você clicar em Rodar agora",
  },
  "pdf.convert": {
    title: "Converter em nota",
    hint: "Transforma o PDF em uma nota editável",
    search: "markdown texto obsidian",
    params: {
      includeFigures: { label: "Levar as figuras" },
      keepAlignment: { label: "Manter o alinhamento", hint: "Guarda textos centralizados e à direita.", advanced: true },
    },
    outputs: { main: "Nota" },
    sentence: (p) =>
      p.includeFigures === false ? "Converter em nota, sem as figuras" : "Converter em nota, com as figuras",
  },
  "pdf.merge": {
    title: "Mesclar PDFs",
    hint: "Junta tudo que chegar em um PDF só",
    search: "juntar unir combinar",
    params: { filename: { label: "Nome do arquivo", placeholder: "mesclado.pdf" } },
    outputs: { main: "PDF mesclado" },
    sentence: (p) =>
      text(p, "filename") ? `Juntar todos em ${short(text(p, "filename"), 60)}` : "Juntar todos em um PDF só",
  },
  "pdf.split": {
    title: "Dividir PDF",
    hint: "Separa um PDF em partes",
    search: "separar cortar partes",
    params: {
      mode: {
        label: "Como dividir",
        options: { every: "A cada tantas páginas", ranges: "Por intervalos", each_page: "Uma por página" },
      },
      every: { label: "Páginas em cada parte", unit: "páginas" },
      ranges: { label: "Intervalos", hint: "Cada intervalo vira um arquivo.", placeholder: "1-3, 5, 8-" },
    },
    outputs: { main: "Partes" },
    sentence: (p) => {
      if (text(p, "mode") === "each_page") return "Dividir em um arquivo por página";
      if (text(p, "mode") === "ranges") {
        return text(p, "ranges") ? `Dividir nas páginas ${short(text(p, "ranges"), 50)}` : "Diga em quais páginas dividir";
      }
      return text(p, "every") === "1" ? "Dividir a cada página" : `Dividir a cada ${text(p, "every") || "10"} páginas`;
    },
  },
  "pdf.extract_pages": {
    title: "Extrair páginas",
    hint: "Leva só as páginas que você quer",
    search: "separar tirar capa",
    params: { ranges: { label: "Páginas", hint: "Exemplo: 1-3, 5, 8-", placeholder: "1-3, 5" } },
    outputs: { main: "PDF com as páginas" },
    sentence: (p) =>
      text(p, "ranges") ? `Levar só as páginas ${short(text(p, "ranges"), 50)}` : "Diga quais páginas levar",
  },
  "pdf.rotate": {
    title: "Girar páginas",
    hint: "Endireita páginas viradas",
    search: "rodar virar rotação",
    params: {
      turn: { label: "Girar", options: { right: "Para a direita", half: "De ponta-cabeça", left: "Para a esquerda" } },
      pages: { label: "Páginas", hint: PAGES_HINT, placeholder: "Todas" },
    },
    outputs: { main: "PDF girado" },
    sentence: (p) =>
      ({ half: "Virar de ponta-cabeça", left: "Girar para a esquerda" })[text(p, "turn")]?.concat(onPages(p)) ??
      `Girar para a direita${onPages(p)}`,
  },
  "pdf.watermark": {
    title: "Pôr marca d'água",
    hint: "Um texto ou uma imagem sobre as páginas",
    search: "carimbo confidencial logo",
    params: {
      mode: { label: "Usar", options: { text: "Um texto", image: "Uma imagem" } },
      text: { label: "Texto", placeholder: "CONFIDENCIAL" },
      image: { label: "Imagem", hint: "PNG ou JPEG.", placeholder: "Escolha a imagem" },
      position: { label: "Lugar", options: POSITIONS },
      opacity: { label: "Força", hint: "Quanto menor, mais transparente.", unit: "%" },
      angle: { label: "Inclinação", unit: "graus", advanced: true },
      size: { label: "Tamanho", unit: "pontos", advanced: true },
      color: { label: "Cor do texto", advanced: true },
      layer: {
        label: "Camada",
        options: { over: "Por cima do conteúdo", under: "Por baixo do conteúdo" },
        advanced: true,
      },
      pages: { label: "Páginas", hint: PAGES_HINT, placeholder: "Todas", advanced: true },
    },
    outputs: { main: "PDF marcado" },
    sentence: (p) => {
      if (text(p, "mode") === "image") {
        return text(p, "image") ? `Marcar com a imagem ${folderName(text(p, "image"))}${onPages(p)}` : "Escolha a imagem da marca d'água";
      }
      return text(p, "text") ? `Marcar com “${short(text(p, "text"), 50)}”${onPages(p)}` : "Escreva o texto da marca d'água";
    },
  },
  "pdf.number_pages": {
    title: "Numerar páginas",
    hint: "Escreve o número em cada página",
    search: "números paginação rodapé",
    params: {
      position: { label: "Lugar", options: POSITIONS },
      format: { label: "Como escrever" },
      startAt: { label: "Começar do número" },
      pages: { label: "Páginas", hint: "Em branco, numera todas. Para pular a capa: 2-", placeholder: "Todas" },
      size: { label: "Tamanho", unit: "pontos", advanced: true },
      margin: { label: "Distância da borda", unit: "pontos", advanced: true },
      color: { label: "Cor", advanced: true },
    },
    outputs: { main: "PDF numerado" },
    sentence: (p) => {
      const first = text(p, "startAt") || "1";
      const sample = (text(p, "format") || "{n}").replaceAll("{n}", first).replaceAll("{total}", "10");
      const place = POSITIONS[text(p, "position")] ?? POSITIONS["bottom-right"];
      return `Escrever “${short(sample, 30)}” ${lowerFirst(place)}${onPages(p)}`;
    },
  },
  "pdf.protect": {
    title: "Proteger com senha",
    hint: "Pede a senha na hora de rodar",
    search: "segurança trancar criptografar",
    params: {},
    outputs: { main: "PDF protegido" },
    sentence: () => "Proteger com a senha que você disser na hora",
  },
  "pdf.unlock": {
    title: "Tirar a senha",
    hint: "Salva uma cópia que abre sem senha",
    search: "desbloquear destrancar",
    params: {},
    outputs: { main: "PDF sem senha" },
    sentence: () => "Tirar a senha, que você diz na hora",
  },
  "pdf.extract_text": {
    title: "Extrair texto",
    hint: "Pega só o texto do PDF",
    search: "copiar ler conteúdo",
    params: { pages: { label: "Páginas", hint: PAGES_HINT, placeholder: "Todas" } },
    outputs: { main: "Texto" },
    sentence: (p) => `Pegar o texto do PDF${onPages(p)}`,
  },
  "ai.ask": {
    title: "Pedir à IA",
    hint: "Resumir, traduzir, explicar…",
    search: "claude codex antigravity resumo tradução",
    params: {
      instruction: {
        label: "O que você quer",
        placeholder: "Resuma em cinco pontos, com linguagem simples.",
        hint: "Escreva como se pedisse a uma pessoa.",
      },
      agent: { label: "Qual IA", options: AGENT_OPTIONS },
      mode: {
        label: "Fazer o pedido",
        options: { each: "Para cada arquivo", all: "Uma vez, com todos juntos" },
      },
    },
    outputs: { main: "Resposta" },
    sentence: (p) =>
      text(p, "instruction")
        ? `${text(p, "mode") === "all" ? "Com todos juntos: " : ""}${short(text(p, "instruction"))}`
        : "Escreva o que a IA deve fazer",
  },
  "ai.decide": {
    title: "Decidir com IA",
    hint: "Uma pergunta com respostas que viram caminhos",
    search: "classificar escolher separar tipo",
    params: {
      question: { label: "Pergunta", placeholder: "Este PDF é um artigo ou uma fatura?" },
      choices: { label: "Respostas possíveis", hint: "De 2 a 6. Cada uma vira um caminho." },
      agent: { label: "Qual IA", options: AGENT_OPTIONS },
    },
    outputs: { unknown: "Não sei" },
    sentence: (p) =>
      text(p, "question") ? short(text(p, "question")) : `Escreva a pergunta: ${joinWords(labels(p, "choices"))}?`,
  },
  "logic.if": {
    title: "Se…",
    hint: "Dois caminhos: um se for verdade, outro se não",
    search: "condição filtro nome páginas tamanho tipo",
    params: {
      field: {
        label: "Olhar para",
        options: {
          name: "Nome do arquivo",
          type: "Tipo",
          pages: "Número de páginas",
          size: "Tamanho do arquivo",
          text: "Texto",
        },
      },
      op: { label: "Comparação", options: IF_OPERATOR },
      value: { label: "Valor" },
    },
    outputs: { yes: "Sim", no: "Não" },
    sentence: (p) => {
      const field = text(p, "field");
      const value = text(p, "value");
      const subject = IF_SUBJECT[field] ?? "o arquivo";
      if (!value) return `Se ${subject}… complete a comparação`;
      if (field === "type") {
        const kind = KIND_WORDS[value as ItemKind]?.one ?? "arquivo";
        return `Se ${text(p, "op") === "not_equals" ? "não for" : "for"} ${kind}`;
      }
      const shown = field === "size" ? formatSize(Number(value)) || "…" : field === "pages" ? value : `“${short(value, 40)}”`;
      return `Se ${subject} ${IF_OPERATOR[text(p, "op")] ?? "é"} ${shown}`;
    },
  },
  "logic.merge_all": {
    title: "Juntar caminhos",
    hint: "Espera todos os caminhos e segue com tudo",
    search: "esperar reunir unir",
    params: {},
    outputs: { main: "Tudo junto" },
    sentence: () => "Esperar tudo chegar e seguir de uma vez",
  },
  "logic.approval": {
    title: "Esperar minha aprovação",
    hint: "O fluxo para e pergunta a você",
    search: "confirmar pausa revisar",
    params: {
      message: { label: "O que perguntar", placeholder: "Posso continuar?" },
    },
    outputs: { approved: "Aprovado", rejected: "Recusado" },
    sentence: (p) => (text(p, "message") ? `Perguntar: “${short(text(p, "message"), 70)}”` : "Parar e perguntar se pode seguir"),
  },
  "output.save_copy": {
    title: "Salvar cópia em pasta",
    hint: "Guarda o arquivo onde você escolher",
    search: "guardar copiar exportar",
    params: {
      folder: { label: "Pasta", hint: "Em branco, usa a pasta de resultados do fluxo.", placeholder: "Pasta de resultados" },
      subfolder: { label: "Dentro da subpasta", placeholder: "Faturas" },
      filename: { label: "Nome do arquivo", hint: "Em branco, mantém o nome.", placeholder: "O mesmo nome" },
    },
    outputs: { main: "Cópia" },
    sentence: (p) => {
      const place = [text(p, "folder") && folderName(text(p, "folder")), text(p, "subfolder")].filter(Boolean).join(" › ");
      const name = text(p, "filename");
      return `Salvar uma cópia em ${short(place || "sua pasta de resultados", 50)}${name ? ` como ${short(name, 40)}` : ""}`;
    },
  },
  "output.save_note": {
    title: "Salvar como nota",
    hint: "Guarda o texto em uma nota nova",
    search: "markdown obsidian guardar resposta",
    params: {
      title: { label: "Título", placeholder: "Resumo" },
      folder: { label: "Pasta", hint: "Em branco, usa a pasta de resultados do fluxo.", placeholder: "Pasta de resultados" },
    },
    outputs: { main: "Nota" },
    sentence: (p) => {
      const folder = text(p, "folder");
      return text(p, "title")
        ? `Salvar a nota ${short(text(p, "title"), 60)}${folder ? ` em ${folderName(folder)}` : ""}`
        : "Dê um título à nota";
    },
  },
  "output.notify": {
    title: "Avisar pelo Folio",
    hint: "O Folio conta para você",
    search: "mensagem notificação alerta",
    params: {
      message: { label: "Mensagem", placeholder: "Pronto! Seus arquivos estão na pasta." },
      tone: {
        label: "Jeito",
        options: { info: "Tranquilo", success: "Boa notícia", celebrate: "Festa", warning: "Atenção" },
      },
    },
    outputs: { main: "Os mesmos arquivos" },
    sentence: (p) => (text(p, "message") ? `Avisar: “${short(text(p, "message"), 80)}”` : "Escreva o que o Folio deve dizer"),
  },
  "output.open_panel": {
    title: "Abrir ao lado",
    hint: "Mostra o arquivo no painel do Folio",
    search: "ver ler painel leitor",
    params: { page: { label: "Na página", hint: "Em branco, abre no começo. Só vale para PDFs.", placeholder: "1" } },
    outputs: { main: "Os mesmos arquivos" },
    sentence: (p) => (text(p, "page") ? `Abrir ao lado, na página ${text(p, "page")}` : "Abrir o resultado ao lado"),
  },
};

/** For a step this version does not know, from a newer Folio. */
const UNKNOWN_STEP: StepWords = {
  title: "Passo desconhecido",
  hint: "Este Folio ainda não conhece este passo",
  params: {},
  outputs: {},
  sentence: () => "Este Folio não conhece este passo. Atualize o app ou apague o passo.",
};

export function stepWords(kind: string): StepWords {
  return STEP_WORDS[kind] ?? UNKNOWN_STEP;
}

export function stepTitle(node: Pick<FlowNode, "kind" | "name">): string {
  return node.name?.trim() || stepWords(node.kind).title;
}

export function outputLabel(node: Pick<FlowNode, "kind" | "params">, port: { id: string; label?: string; isError?: boolean }): string {
  if (port.isError) return "Se der erro";
  return port.label?.trim() || stepWords(node.kind).outputs[port.id] || "Resposta sem nome";
}

export const VARIABLE_WORDS: Record<string, { label: string; hint: string }> = {
  "file.name": { label: "nome do arquivo", hint: "artigo.pdf" },
  "file.stem": { label: "nome sem o final", hint: "artigo" },
  "file.ext": { label: "final do nome", hint: "pdf" },
  "file.folder": { label: "pasta do arquivo", hint: "Downloads" },
  text: { label: "texto", hint: "O texto que chegou neste passo" },
  date: { label: "data", hint: "2026-12-22" },
  time: { label: "hora", hint: "14:30" },
  year: { label: "ano", hint: "2026" },
  month: { label: "mês", hint: "12" },
  day: { label: "dia", hint: "22" },
  count: { label: "quantidade", hint: "Quantos arquivos chegaram" },
  "flow.name": { label: "nome do fluxo", hint: "O nome lá do alto" },
};

export const NUMBERING_WORDS: Record<string, string> = {
  n: "número da página",
  total: "total de páginas",
};

/** What is wrong, in a way that says what to do. */
export const PROBLEM_WORDS: Record<string, string> = {
  unsupported_version: "Este fluxo foi feito em outra versão do Folio. Atualize o app para usar.",
  invalid_flow_id: "Não consegui reconhecer este fluxo. Duplique-o para continuar.",
  empty_flow_name: "Dê um nome ao fluxo.",
  flow_name_too_long: "O nome do fluxo está longo demais.",
  invalid_flow_name: "O nome do fluxo tem caracteres que não dá para usar.",
  unsafe_path: "Este nome ou pasta tem algo que não dá para usar, como barras ou dois-pontos.",
  invalid_max_ai_calls: "O limite de pedidos à IA vai de 1 a 500.",
  too_many_nodes: "Cabem até 100 passos em um fluxo.",
  too_many_edges: "São ligações demais para um fluxo só.",
  missing_trigger: "Falta dizer quando o fluxo começa.",
  multiple_triggers: "Um fluxo começa de um jeito só. Apague este ou o outro começo.",
  invalid_node_id: "Este passo veio com defeito. Apague e adicione de novo.",
  duplicate_node_id: "Este passo está repetido. Apague um deles.",
  invalid_node_name: "O nome do passo tem caracteres que não dá para usar.",
  node_name_too_long: "O nome do passo está longo demais.",
  invalid_position: "Este passo está fora do lugar. Use Arrumar.",
  unknown_step_kind: "Este Folio não conhece este passo.",
  invalid_retries: "Dá para tentar de novo até 3 vezes.",
  trigger_cannot_branch: "O começo do fluxo não tem caminho de erro.",
  dangling_edge: "Uma ligação ficou solta. Desfaça ou ligue de novo.",
  self_loop: "Este passo está ligado nele mesmo.",
  edge_into_trigger: "Nada pode vir antes do começo do fluxo.",
  duplicate_edge: "Esta ligação está repetida.",
  unknown_output_port: "Uma ligação sai de um caminho que não existe mais.",
  incompatible_types: "Este passo não sabe usar o que chega nele.",
  cycle_detected: "Os passos dão voltas. Desfaça uma das ligações.",
  unreachable_node: "Nada chega neste passo. Ligue-o a outro.",
  password_in_flow: "Senhas não ficam guardadas em fluxos. O Folio pede na hora.",
  unknown_param: "Este passo tem um ajuste que o Folio não conhece.",
  missing_required_param: "Falta preencher.",
  invalid_param_type: "Este valor não serve aqui.",
  param_out_of_range: "Este valor passou do limite.",
  param_too_long: "Está longo demais.",
  invalid_enum_value: "Escolha uma das opções.",
  invalid_page_ranges: "Não entendi as páginas. Exemplo: 1-3, 5, 8-",
  invalid_color: "Escolha uma cor.",
  invalid_time: "Use um horário como 09:30.",
  invalid_choices: "Dê de 2 a 6 respostas, todas com nome.",
  duplicate_choice_id: "Há duas respostas iguais.",
  reserved_choice_id: "Não dá para usar esta resposta. Tente outro nome.",
  incompatible_condition: "Esta comparação não combina com o que você escolheu olhar.",
  invalid_template: "Há chaves { } sobrando no texto.",
  unknown_template_var: "Há uma informação que não existe mais. Apague-a do texto.",
  template_step_not_upstream: "A resposta usada aqui vem de um passo que ainda não rodou.",
};

export function problemText(code: string): string {
  return PROBLEM_WORDS[code] ?? "Algo neste passo precisa da sua atenção.";
}

/** The problem with the name of the setting it is about. */
export function problemLine(problem: { code: string; field?: string }, kind?: string): string {
  const label = kind && problem.field ? stepWords(kind).params[problem.field]?.label : undefined;
  return label ? `${label}: ${lowerFirst(problemText(problem.code))}` : problemText(problem.code);
}

const kindList = (kinds: readonly ItemKind[]): string => joinWords(kinds.map((k) => KIND_WORDS[k].many));

/** Why two steps cannot be connected. */
export function refusalText(refusal: Refusal, target?: string): string {
  switch (refusal.code) {
    case "self_loop":
      return "Um passo não pode vir depois dele mesmo.";
    case "target_is_trigger":
      return "Esse é o começo do fluxo: nada vem antes dele.";
    case "duplicate":
      return "Esses passos já estão ligados.";
    case "cycle":
      return "Assim o fluxo daria voltas sem fim.";
    case "incompatible":
      return `${target ? `“${target}”` : "Esse passo"} precisa de ${kindList(refusal.accepted)}, e daqui saem ${kindList(refusal.produced)}.`;
    case "missing":
      return "Não encontrei um desses passos.";
  }
}

export const ERROR_POLICY_WORDS = {
  stop: { label: "Parar tudo", hint: "O fluxo termina ali e o Folio avisa." },
  continue: { label: "Pular e continuar", hint: "O arquivo com erro fica de fora e os outros seguem." },
  branch: { label: "Seguir por outro caminho", hint: "O passo ganha a saída “Se der erro”." },
} as const;

export const STEP_STATUS_WORDS: Record<StepStatus, string> = {
  waiting: "Na fila",
  running: "Trabalhando",
  done: "Pronto",
  skipped: "Não precisou",
  failed: "Deu errado",
  needs_approval: "Esperando sua aprovação",
  needs_password: "Esperando a senha",
  cancelled: "Parado",
};

export const RUN_STATUS_WORDS: Record<RunStatus, string> = {
  running: "Rodando",
  paused: "Esperando você",
  succeeded: "Deu certo",
  failed: "Deu errado",
  cancelled: "Você parou",
  limit_reached: "Passou do limite",
  interrupted: "Foi interrompido",
};

export const ORIGIN_WORDS: Record<string, string> = {
  app: "por você",
  cli: "pelo terminal",
  chat: "pelo chat",
  automation: "sozinho",
};

export const TEMPLATE_WORDS: Record<string, { title: string; text: string }> = {
  "downloads-triage": {
    title: "Organizar os Downloads",
    text: "A IA separa artigos de faturas. Artigos viram nota com resumo; faturas vão numeradas para a pasta Faturas.",
  },
  "summarize-new-notes": {
    title: "Resumir cada nota nova",
    text: "Toda vez que uma conversão termina, a IA escreve um resumo ao lado da nota.",
  },
  "number-merged-pdfs": {
    title: "Numerar o que você mescla",
    text: "Mesclou PDFs? Eles ganham números de página e abrem ao lado.",
  },
  "explain-failure": {
    title: "Entender o que deu errado",
    text: "Quando uma tarefa falha, a IA explica o motivo e sugere o que fazer.",
  },
  "prepare-for-sharing": {
    title: "Preparar para enviar",
    text: "Marca d'água com a data, sua aprovação e uma senha, nesta ordem.",
  },
  "split-large-pdfs": {
    title: "Dividir PDFs compridos",
    text: "Os que passam de 20 páginas viram partes de 10; os outros seguem inteiros.",
  },
};
