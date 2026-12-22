import type { ViewId } from "@/app/navigation";
import type {
  AgentContext,
  AgentErrorCode,
  AgentEvent,
  AgentId,
  AgentInfo,
  OpenDocumentContext,
  ToolStatus,
} from "./agent-api";
import type { MascotExpression } from "./feed";

/** Maximum number of chat conversations kept in localStorage. */
export const MAX_CHATS = 20;

export const CHAT_HISTORY_STORAGE_KEY = "folio.chat.history.v1";
export const CHAT_PRIVACY_SEEN_KEY = "folio.chat.privacy_seen.v1";

export interface ChatToolStep {
  id: string;
  label: string;
  status: ToolStatus;
}

export interface ChatMessageError {
  code: AgentErrorCode;
  detail: string;
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant" | "notice";
  text: string;
  createdAt: number;
  attachments?: string[];
  openDocument?: OpenDocumentContext | null;
  tools?: ChatToolStep[];
  outputs?: string[];
  streaming?: boolean;
  denied?: boolean;
  /** The user stopped this answer. */
  stopped?: boolean;
  /** Agent that gave this answer, so an old error never names another one. */
  agent?: AgentId;
  error?: ChatMessageError | null;
}

export interface ChatSession {
  id: string;
  title: string;
  agent: AgentId;
  sessionId: string | null;
  messages: ChatMessage[];
  createdAt: number;
  updatedAt: number;
  pendingRecap: string | null;
}

export interface RunningTurn {
  chatId: string;
  /** `null` until the backend gives the turn its number. */
  turn: number | null;
  assistantMessageId: string;
  usedSessionId: string | null;
  retriedLostSession: boolean;
  originalText: string;
  originalContext: AgentContext;
  originalAttachments: string[];
}

export interface ChatState {
  chats: ChatSession[];
  activeChatId: string;
  runningTurn: RunningTurn | null;
}

export interface ChatSuggestion {
  label: string;
  prompt: string;
  /** Makes no sense without a file: ask for one before sending. */
  needsFile?: boolean;
}

export interface ChatErrorCopy {
  message: string;
  hint?: string;
  command?: string;
  installHint?: string;
  detail?: string;
  canSwitchAgent: boolean;
}

export interface ExtractedDocumentPath {
  path: string;
  kind: "pdf" | "note";
  name: string;
}

export const AGENT_DISPLAY_NAMES: Record<AgentId, string> = {
  claude: "Claude Code",
  codex: "Codex",
  agy: "Antigravity",
};

let idCounter = 0;
export function nextChatId(prefix = "chat"): string {
  idCounter += 1;
  return `${prefix}-${Date.now()}-${idCounter}`;
}

export function createChatSession(
  agent: AgentId = "claude",
  now: number = Date.now(),
  id: string = nextChatId("chat"),
): ChatSession {
  return {
    id,
    title: "Nova conversa",
    agent,
    sessionId: null,
    messages: [],
    createdAt: now,
    updatedAt: now,
    pendingRecap: null,
  };
}

export function createInitialChatState(
  agent: AgentId = "claude",
  now: number = Date.now(),
  storedChats?: ChatSession[],
): ChatState {
  const valid = storedChats && storedChats.length > 0 ? pruneHistory(storedChats) : [];
  if (valid.length > 0) {
    return {
      chats: valid,
      activeChatId: valid[0].id,
      runningTurn: null,
    };
  }
  const fresh = createChatSession(agent, now);
  return {
    chats: [fresh],
    activeChatId: fresh.id,
    runningTurn: null,
  };
}

/** Keep the 20 latest chats ordered newest first. */
export function pruneHistory(chats: readonly ChatSession[]): ChatSession[] {
  return [...chats]
    .sort((a, b) => b.updatedAt - a.updatedAt)
    .slice(0, MAX_CHATS);
}

export function deriveChatTitle(text: string): string {
  const collapsed = text.replace(/\s+/g, " ").trim();
  if (!collapsed) return "Nova conversa";
  if (collapsed.length <= 60) return collapsed;
  return `${collapsed.slice(0, 57).trimEnd()}…`;
}

export function serializeChats(chats: readonly ChatSession[]): string {
  const cleaned = pruneHistory(chats).map((chat) => ({
    ...chat,
    messages: chat.messages.map((msg) => ({
      ...msg,
      streaming: false,
    })),
  }));
  return JSON.stringify(cleaned);
}

const VALID_AGENTS = new Set<string>(["claude", "codex", "agy"]);

export function deserializeChats(raw: string | null): ChatSession[] {
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const valid: ChatSession[] = [];
    for (const item of parsed) {
      if (!item || typeof item !== "object") continue;
      const obj = item as Partial<ChatSession>;
      if (typeof obj.id !== "string" || !obj.id) continue;
      if (typeof obj.agent !== "string" || !VALID_AGENTS.has(obj.agent)) continue;
      if (!Array.isArray(obj.messages)) continue;
      const messages: ChatMessage[] = [];
      for (const m of obj.messages) {
        if (!m || typeof m !== "object") continue;
        const msg = m as Partial<ChatMessage>;
        if (
          typeof msg.id !== "string" ||
          (msg.role !== "user" && msg.role !== "assistant" && msg.role !== "notice") ||
          typeof msg.text !== "string"
        ) {
          continue;
        }
        messages.push({
          id: msg.id,
          role: msg.role,
          text: msg.text,
          createdAt: typeof msg.createdAt === "number" ? msg.createdAt : 0,
          attachments: Array.isArray(msg.attachments)
            ? msg.attachments.filter((p): p is string => typeof p === "string")
            : undefined,
          openDocument: msg.openDocument ?? undefined,
          tools: Array.isArray(msg.tools) ? msg.tools : undefined,
          outputs: Array.isArray(msg.outputs)
            ? msg.outputs.filter((p): p is string => typeof p === "string")
            : undefined,
          streaming: false,
          denied: Boolean(msg.denied),
          stopped: Boolean(msg.stopped),
          agent: msg.agent && VALID_AGENTS.has(msg.agent) ? msg.agent : undefined,
          error: msg.error ?? null,
        });
      }
      valid.push({
        id: obj.id,
        title: typeof obj.title === "string" && obj.title ? obj.title : "Nova conversa",
        agent: obj.agent as AgentId,
        sessionId: typeof obj.sessionId === "string" ? obj.sessionId : null,
        messages,
        createdAt: typeof obj.createdAt === "number" ? obj.createdAt : 0,
        updatedAt: typeof obj.updatedAt === "number" ? obj.updatedAt : 0,
        pendingRecap: typeof obj.pendingRecap === "string" ? obj.pendingRecap : null,
      });
    }
    return pruneHistory(valid);
  } catch {
    return [];
  }
}

/** Open an empty chat, reusing one that is already empty so blanks never push real chats out. */
export function openNewChat(
  state: ChatState,
  agent: AgentId,
  now: number = Date.now(),
): ChatState {
  const blank = state.chats.find((c) => c.messages.length === 0);
  const fresh = blank
    ? { ...blank, agent, sessionId: null, pendingRecap: null, updatedAt: now }
    : createChatSession(agent, now);
  return {
    ...state,
    chats: pruneHistory([fresh, ...state.chats.filter((c) => c.id !== fresh.id)]),
    activeChatId: fresh.id,
  };
}

export interface AnswerToContinue {
  agent: AgentId;
  sessionId: string | null;
  question: string;
  answer: string;
  files: readonly string[];
  /** Files the answer made. */
  outputs: readonly string[];
}

/** A new chat that begins with a question already answered outside the chat, by a rule. */
export function openChatFromAnswer(
  state: ChatState,
  { agent, sessionId, question, answer, files, outputs }: AnswerToContinue,
  now: number = Date.now(),
): ChatState {
  const opened = openNewChat(state, agent, now);
  const messages: ChatMessage[] = [
    {
      id: nextChatId("msg"),
      role: "user",
      text: question,
      createdAt: now,
      attachments: files.length > 0 ? [...files] : undefined,
    },
    {
      id: nextChatId("msg"),
      role: "assistant",
      text: answer,
      createdAt: now,
      outputs: [...outputs],
      agent,
      error: null,
    },
  ];
  // Without a session the agent only knows what it is told, and a recap would cut the answer.
  const recap = sessionId
    ? null
    : `Antes desta conversa, você respondeu a este pedido:\n${question}\n\nSua resposta:\n${answer.slice(0, 12_000)}`;
  return {
    ...opened,
    chats: opened.chats.map((chat) =>
      chat.id === opened.activeChatId
        ? { ...chat, title: deriveChatTitle(question), sessionId, pendingRecap: recap, messages }
        : chat,
    ),
  };
}

export function deleteChatFromState(
  state: ChatState,
  chatId: string,
  fallbackAgent: AgentId,
  now: number = Date.now(),
): ChatState {
  const remaining = state.chats.filter((c) => c.id !== chatId);
  const runningTurn = state.runningTurn?.chatId === chatId ? null : state.runningTurn;
  if (remaining.length === 0) {
    const fresh = createChatSession(fallbackAgent, now);
    return { chats: [fresh], activeChatId: fresh.id, runningTurn };
  }
  const activeChatId =
    state.activeChatId === chatId ? remaining[0].id : state.activeChatId;
  return {
    chats: remaining,
    activeChatId,
    runningTurn,
  };
}

export function selectDefaultAgent(
  agents: readonly AgentInfo[],
  preferred: AgentId | null,
): AgentId | null {
  if (agents.length === 0) return null;
  if (preferred) {
    const pref = agents.find((a) => a.id === preferred);
    if (pref?.state === "ready") return pref.id;
  }
  const firstReady = agents.find((a) => a.state === "ready");
  if (firstReady) return firstReady.id;
  if (preferred && agents.some((a) => a.id === preferred)) return preferred;
  return agents[0].id;
}

/** Build a short, bounded recap of a conversation for agent switching or session recovery. */
export function buildConversationRecap(
  messages: readonly ChatMessage[],
  maxChars = 1600,
): string {
  const turns = messages.filter(
    (m) => (m.role === "user" || m.role === "assistant") && m.text.trim().length > 0,
  );
  if (turns.length === 0) return "";

  const lines: string[] = [];
  let used = 0;
  for (let i = turns.length - 1; i >= 0; i -= 1) {
    const msg = turns[i];
    const who = msg.role === "user" ? "Usuário" : "Assistente";
    const compact = msg.text.replace(/\s+/g, " ").trim();
    const snippet = compact.length > 260 ? `${compact.slice(0, 257).trimEnd()}…` : compact;
    const line = `- ${who}: ${snippet}`;
    if (lines.length > 0 && used + line.length + 1 > maxChars) break;
    lines.push(line);
    used += line.length + 1;
    if (lines.length >= 10) break;
  }

  lines.reverse();
  return `Resumo curto da conversa anterior:\n${lines.join("\n")}`;
}

/**
 * What the agent must be told about earlier messages. A chat without a session
 * (another agent, a first turn that was stopped or failed) starts from a recap.
 */
export function recapForNextTurn(chat: ChatSession): string {
  if (chat.pendingRecap) return chat.pendingRecap;
  if (chat.sessionId) return "";
  // A message that never got an answer is not part of the conversation yet.
  const unanswered = (m: ChatMessage | undefined) =>
    m?.role === "assistant" && Boolean(m.error) && !m.text.trim();
  return buildConversationRecap(
    chat.messages.filter((_, i) => !unanswered(chat.messages[i + 1])),
  );
}

export function switchChatAgent(
  chat: ChatSession,
  nextAgent: AgentId,
  nextAgentName: string,
  now: number = Date.now(),
): ChatSession {
  if (chat.agent === nextAgent) return chat;
  const hasConversation = chat.messages.some(
    (m) => m.role === "user" || m.role === "assistant",
  );
  if (!hasConversation) {
    return {
      ...chat,
      agent: nextAgent,
      sessionId: null,
      pendingRecap: null,
    };
  }
  const recap = buildConversationRecap(chat.messages);
  const notice: ChatMessage = {
    id: nextChatId("notice"),
    role: "notice",
    text: `Você trocou para ${nextAgentName}. Vou continuar em uma sessão nova levando um resumo desta conversa.`,
    createdAt: now,
  };
  return {
    ...chat,
    agent: nextAgent,
    sessionId: null,
    pendingRecap: recap || null,
    messages: [...chat.messages, notice],
    updatedAt: now,
  };
}

export interface StartTurnInput {
  chatId: string;
  turn: number | null;
  text: string;
  context: AgentContext;
  attachments: string[];
  usedSessionId?: string | null;
  retriedLostSession?: boolean;
  /** Reuse existing assistant message id when auto-retrying a lost session. */
  reuseAssistantMessageId?: string;
  noticeText?: string;
  now?: number;
}

export function startChatTurn(state: ChatState, input: StartTurnInput): ChatState {
  const now = input.now ?? Date.now();
  const assistantMessageId = input.reuseAssistantMessageId ?? nextChatId("msg");

  const updatedChats = state.chats.map((chat) => {
    if (chat.id !== input.chatId) return chat;
    const nextMessages = [...chat.messages];

    if (input.noticeText) {
      // The notice explains the answer, so it goes above it.
      const answer = nextMessages.findIndex((m) => m.id === input.reuseAssistantMessageId);
      nextMessages.splice(answer >= 0 ? answer : nextMessages.length, 0, {
        id: nextChatId("notice"),
        role: "notice",
        text: input.noticeText,
        createdAt: now,
      });
    }

    if (input.reuseAssistantMessageId) {
      const idx = nextMessages.findIndex((m) => m.id === input.reuseAssistantMessageId);
      const replacement: ChatMessage = {
        id: assistantMessageId,
        role: "assistant",
        text: "",
        createdAt: now,
        tools: [],
        outputs: [],
        streaming: true,
        denied: false,
        agent: chat.agent,
        error: null,
      };
      if (idx >= 0) nextMessages[idx] = replacement;
      else nextMessages.push(replacement);
    } else {
      const userMsg: ChatMessage = {
        id: nextChatId("msg"),
        role: "user",
        text: input.text,
        createdAt: now,
        attachments: input.attachments.length > 0 ? [...input.attachments] : undefined,
        openDocument: input.context.openDocument ?? undefined,
      };
      const assistantMsg: ChatMessage = {
        id: assistantMessageId,
        role: "assistant",
        text: "",
        createdAt: now,
        tools: [],
        outputs: [],
        streaming: true,
        denied: false,
        agent: chat.agent,
        error: null,
      };
      nextMessages.push(userMsg, assistantMsg);
    }

    const isFirstUser = !chat.messages.some((m) => m.role === "user");
    return {
      ...chat,
      title: isFirstUser ? deriveChatTitle(input.text) : chat.title,
      sessionId: input.retriedLostSession ? null : chat.sessionId,
      pendingRecap: null,
      messages: nextMessages,
      updatedAt: now,
    };
  });

  return {
    chats: pruneHistory(updatedChats),
    activeChatId: state.activeChatId,
    runningTurn: {
      chatId: input.chatId,
      turn: input.turn,
      assistantMessageId,
      usedSessionId: input.usedSessionId ?? null,
      retriedLostSession: Boolean(input.retriedLostSession),
      originalText: input.text,
      originalContext: input.context,
      originalAttachments: [...input.attachments],
    },
  };
}

/** Give the turn that is waiting for the backend its number. */
export function confirmTurn(
  state: ChatState,
  assistantMessageId: string,
  turn: number,
): ChatState {
  const running = state.runningTurn;
  if (!running || running.assistantMessageId !== assistantMessageId) return state;
  return { ...state, runningTurn: { ...running, turn } };
}

/** Whether an error looks like the agent lost or forgot the resumed session id. */
export function isLostSessionError(code: AgentErrorCode, detail: string): boolean {
  if (code !== "failed") return false;
  const lower = detail.toLowerCase();
  return (
    (lower.includes("session") &&
      (lower.includes("not found") ||
        lower.includes("no conversation") ||
        lower.includes("invalid") ||
        lower.includes("expired") ||
        lower.includes("unknown") ||
        lower.includes("missing") ||
        lower.includes("does not exist"))) ||
    (lower.includes("thread") &&
      (lower.includes("not found") || lower.includes("missing") || lower.includes("invalid"))) ||
    lower.includes("no rollout found") ||
    lower.includes("could not resume") ||
    lower.includes("failed to resume") ||
    lower.includes("resume failed")
  );
}

export const FORGOTTEN_SESSION_NOTICE =
  "O Antigravity tinha perdido a conversa anterior e respondeu em uma nova. Na próxima mensagem eu mando um resumo do que já falamos.";

export interface ApplyEventResult {
  state: ChatState;
  sessionLost?: boolean;
  finished?: {
    denied: boolean;
    hadError: boolean;
    hadText: boolean;
  };
}

export function applyAgentEvent(
  state: ChatState,
  event: AgentEvent,
  now: number = Date.now(),
): ApplyEventResult {
  const active = state.runningTurn;
  if (!active || active.chatId !== event.chatId || active.turn !== event.turn) {
    return { state };
  }

  let finished: ApplyEventResult["finished"];
  let sessionLost = false;
  let clearRunning = false;
  let forgotten = false;

  const chats = state.chats.map((chat) => {
    if (chat.id !== event.chatId) return chat;
    let nextSessionId = chat.sessionId;
    const messages = chat.messages.map((msg) => {
      if (msg.id !== active.assistantMessageId) return msg;

      if (event.type === "text") {
        return {
          ...msg,
          text: msg.text + event.delta,
        };
      }

      if (event.type === "tool") {
        const current = msg.tools ? [...msg.tools] : [];
        const existingIdx = current.findIndex((t) => t.id === event.id);
        const step: ChatToolStep = {
          id: event.id,
          label: event.label,
          status: event.status,
        };
        if (existingIdx >= 0) current[existingIdx] = step;
        else current.push(step);
        return {
          ...msg,
          tools: current,
        };
      }

      if (event.type === "done") {
        clearRunning = true;
        if (event.sessionId && event.sessionId.trim()) {
          nextSessionId = event.sessionId.trim();
          // Antigravity's side starts over silently when it lost the session.
          forgotten =
            chat.agent === "agy" &&
            active.usedSessionId !== null &&
            nextSessionId !== active.usedSessionId;
        }
        const hadText = msg.text.trim().length > 0;
        const deniedNoText = event.denied && !hadText;
        finished = { denied: deniedNoText, hadError: false, hadText };
        return {
          ...msg,
          streaming: false,
          denied: deniedNoText,
        };
      }

      // event.type === "error"
      clearRunning = true;
      if (
        active.usedSessionId &&
        !active.retriedLostSession &&
        !msg.text.trim() &&
        isLostSessionError(event.code, event.detail)
      ) {
        sessionLost = true;
        nextSessionId = null;
        return msg;
      }
      finished = { denied: false, hadError: true, hadText: msg.text.trim().length > 0 };
      return {
        ...msg,
        streaming: false,
        error: { code: event.code, detail: event.detail },
      };
    });

    if (forgotten) {
      const answered = messages.findIndex((m) => m.id === active.assistantMessageId);
      const earlier = messages.slice(0, Math.max(0, answered - 1));
      messages.push({
        id: nextChatId("notice"),
        role: "notice",
        text: FORGOTTEN_SESSION_NOTICE,
        createdAt: now,
      });
      return {
        ...chat,
        sessionId: nextSessionId,
        pendingRecap: buildConversationRecap(earlier) || null,
        messages,
        updatedAt: now,
      };
    }

    return {
      ...chat,
      sessionId: nextSessionId,
      messages,
      updatedAt: now,
    };
  });

  return {
    state: {
      chats,
      activeChatId: state.activeChatId,
      runningTurn: clearRunning ? null : state.runningTurn,
    },
    sessionLost: sessionLost || undefined,
    finished,
  };
}

export function markRunningTurnStopped(state: ChatState, now: number = Date.now()): ChatState {
  const active = state.runningTurn;
  if (!active) return state;
  const chats = state.chats.map((chat) => {
    if (chat.id !== active.chatId) return chat;
    return {
      ...chat,
      updatedAt: now,
      messages: chat.messages.map((msg) =>
        msg.id === active.assistantMessageId
          ? {
              ...msg,
              streaming: false,
              stopped: true,
              tools: msg.tools?.map((t) =>
                t.status === "running" ? { ...t, status: "failed" as const } : t,
              ),
            }
          : msg,
      ),
    };
  });
  return {
    chats,
    activeChatId: state.activeChatId,
    runningTurn: null,
  };
}

/** Attach files produced by a chat-origin live job to the active or latest assistant message. */
export function attachChatOutputs(state: ChatState, paths: readonly string[]): ChatState {
  const clean = paths.filter((p) => p.trim().length > 0);
  if (clean.length === 0) return state;

  const targetChatId = state.runningTurn?.chatId ?? state.activeChatId;
  const targetMsgId = state.runningTurn?.assistantMessageId ?? null;

  const chats = state.chats.map((chat) => {
    if (chat.id !== targetChatId) return chat;
    let idx = targetMsgId
      ? chat.messages.findIndex((m) => m.id === targetMsgId)
      : -1;
    if (idx < 0) {
      for (let i = chat.messages.length - 1; i >= 0; i -= 1) {
        if (chat.messages[i].role === "assistant") {
          idx = i;
          break;
        }
      }
    }
    if (idx < 0) return chat;

    const msg = chat.messages[idx];
    const merged = Array.from(new Set([...(msg.outputs ?? []), ...clean]));
    const messages = [...chat.messages];
    messages[idx] = { ...msg, outputs: merged };
    return { ...chat, messages };
  });

  return { ...state, chats };
}

export function formatUnsupportedReason(reason: string | null): string {
  if (!reason || !reason.trim()) {
    return "Esse agente não pode rodar com os limites de segurança do Folio agora.";
  }
  const lower = reason.toLowerCase();
  if (lower.includes("windows")) {
    return "No Windows, só o Claude Code está disponível nesta versão enquanto testamos os limites dos outros agentes.";
  }
  return reason;
}

export function formatAgentError(
  code: AgentErrorCode,
  detail: string,
  agent: Pick<AgentInfo, "id" | "name"> & Partial<AgentInfo> | undefined,
  readyAlternatives: readonly AgentInfo[],
): ChatErrorCopy {
  const name = agent?.name ?? "agente";
  const canSwitchAgent = readyAlternatives.some((a) => a.id !== agent?.id);

  switch (code) {
    case "signed_out":
      return {
        message: `O ${name} não está logado neste computador.`,
        hint: "Entre pelo terminal ou troque para outro agente pronto.",
        command: agent?.loginCommand,
        canSwitchAgent,
      };
    case "limit":
      return {
        message: `O ${name} atingiu o limite de uso agora.`,
        hint: canSwitchAgent
          ? "Você pode trocar de agente e continuar daqui, ou tentar de novo mais tarde."
          : "Espere um pouco e tente de novo.",
        canSwitchAgent,
      };
    case "model":
      return {
        message: `O modelo configurado no ${name} não está disponível.`,
        hint: canSwitchAgent
          ? "Troque para outro agente ou ajuste o modelo padrão dele no terminal."
          : "Confira o modelo padrão dele no terminal e tente de novo.",
        canSwitchAgent,
      };
    case "not_installed":
      return {
        message: `Não achei o ${name} instalado neste computador.`,
        hint: canSwitchAgent
          ? "Instale esse agente ou troque para outro que já está pronto."
          : "Instale o agente abaixo e clique em atualizar.",
        installHint: agent?.installHint,
        canSwitchAgent,
      };
    default:
      return {
        message: `Não consegui terminar essa resposta com o ${name}.`,
        hint: canSwitchAgent
          ? "Tente de novo ou troque para outro agente."
          : "Tente enviar de novo em um instante.",
        detail: detail.trim() || undefined,
        canSwitchAgent,
      };
  }
}

export function buildSuggestions(
  view: ViewId,
  openDocument: OpenDocumentContext | null,
): ChatSuggestion[] {
  if (openDocument?.kind === "pdf") {
    return [
      {
        label: "Resumir este PDF",
        prompt: "Faça um resumo claro dos pontos principais deste PDF.",
      },
      {
        label: "Converter em nota",
        prompt: "Converta este PDF em uma nota Markdown na minha pasta de destino e abra para mim.",
      },
      {
        label: "Extrair páginas importantes",
        prompt: "Veja o índice ou seções deste PDF e me ajude a extrair só as páginas principais.",
      },
      {
        label: "Proteger com senha",
        prompt: "Quero colocar senha neste PDF. Abra a ferramenta certa com ele carregado.",
      },
    ];
  }

  if (openDocument?.kind === "note") {
    return [
      {
        label: "Resumir esta nota",
        prompt: "Faça um resumo curto desta nota destacando as conclusões.",
      },
      {
        label: "Listar tópicos-chave",
        prompt: "Extraia uma lista direta com os conceitos e pontos mais importantes desta nota.",
      },
      {
        label: "Criar nota de revisão",
        prompt: "Crie uma nova nota de revisão com perguntas e respostas sobre este conteúdo.",
      },
      {
        label: "Checar pontos confusos",
        prompt: "Aponte o que está mais denso nesta nota e explique de um jeito mais simples.",
      },
    ];
  }

  switch (view) {
    case "tool:pdf-to-markdown":
      return [
        {
          label: "Converter um PDF",
          prompt: "Converta o PDF que eu anexar em uma nota Markdown e abra o resultado.",
          needsFile: true,
        },
        {
          label: "Explicar as opções",
          prompt: "Quando vale a pena marcar 'Manter alinhamento' ou pular imagens na conversão?",
        },
        {
          label: "Organizar notas geradas",
          prompt: "Quais boas práticas ajudam a manter minhas notas convertidas fáceis de achar?",
        },
        {
          label: "Abrir leitor de notas",
          prompt: "Me leve para o Leitor de Markdown para eu revisar minhas notas.",
        },
      ];
    case "tool:merge-pdf":
      return [
        {
          label: "Juntar PDFs em ordem",
          prompt: "Anexei alguns PDFs. Mescle todos na ordem certa e abra o resultado para eu conferir.",
          needsFile: true,
        },
        {
          label: "Conferir PDFs travados",
          prompt: "Como faço se um dos PDFs que quero mesclar estiver protegido por senha?",
        },
        {
          label: "Mesclar e proteger",
          prompt: "Depois de juntar meus PDFs, me leve para proteger o arquivo final com senha.",
        },
        {
          label: "Dividir em vez de mesclar",
          prompt: "Na verdade quero separar páginas de um PDF. Abra a ferramenta de dividir.",
        },
      ];
    case "tool:split-pdf":
      return [
        {
          label: "Separar capítulos",
          prompt: "Anexei um PDF. Veja quantas páginas ele tem e me ajude a dividir por partes.",
          needsFile: true,
        },
        {
          label: "Extrair só um trecho",
          prompt: "Extraia só as páginas que eu pedir em um PDF separado.",
          needsFile: true,
        },
        {
          label: "Uma página por arquivo",
          prompt: "Divida o PDF anexado salvando cada página em um arquivo próprio.",
          needsFile: true,
        },
        {
          label: "Converter depois",
          prompt: "Extraia a parte principal do PDF e já converta em nota Markdown.",
          needsFile: true,
        },
      ];
    case "tool:protect-pdf":
    case "tool:unlock-pdf":
      return [
        {
          label: "Checar se tem senha",
          prompt: "Anexei um PDF. Verifique se ele está protegido ou tem assinatura digital.",
          needsFile: true,
        },
        {
          label: "Abrir desbloqueio",
          prompt: "Abra a ferramenta Desbloquear PDF para eu tirar a senha com segurança.",
        },
        {
          label: "Abrir proteção",
          prompt: "Abra a ferramenta Proteger PDF para eu colocar uma senha AES-256.",
        },
        {
          label: "Cuidados com assinatura",
          prompt: "O que acontece com a assinatura digital quando eu protejo ou edito um PDF?",
        },
      ];
    default:
      return [
        {
          label: "Resumir um PDF",
          prompt: "Faça um resumo direto dos pontos principais deste PDF.",
          needsFile: true,
        },
        {
          label: "Converter para nota",
          prompt: "Converta este PDF em nota Markdown na minha pasta e abra no painel.",
          needsFile: true,
        },
        {
          label: "Juntar ou dividir PDFs",
          prompt: "Me ajude a juntar ou separar páginas dos PDFs que eu anexar.",
        },
        {
          label: "O que você faz?",
          prompt: "Me conte rapidinho com o que você consegue me ajudar nos meus PDFs e notas.",
        },
      ];
  }
}

export function basenameOfPath(path: string): string {
  const cleaned = path.replace(/[\\/]+$/, "");
  const idx = Math.max(cleaned.lastIndexOf("/"), cleaned.lastIndexOf("\\"));
  return idx >= 0 ? cleaned.slice(idx + 1) : cleaned;
}

export function documentKindForPath(path: string): "pdf" | "note" | null {
  const lower = path.trim().toLowerCase();
  if (lower.endsWith(".pdf")) return "pdf";
  if (lower.endsWith(".md") || lower.endsWith(".markdown")) return "note";
  return null;
}

/** Whether a single string (such as an inline code span) is an absolute PDF or Markdown path. */
export function parseAbsoluteDocumentPath(raw: string): ExtractedDocumentPath | null {
  const trimmed = raw.trim().replace(/^["'`]+|["'`.,;:!?)]+$/g, "");
  if (!trimmed || trimmed.includes("\n") || trimmed.includes("\0")) return null;
  if (/^[a-z][a-z\d+.-]+:\/\//i.test(trimmed)) return null;
  const isPosixAbs = trimmed.startsWith("/") && !trimmed.startsWith("//");
  const isWinAbs = /^[a-zA-Z]:[\\/]/.test(trimmed);
  if (!isPosixAbs && !isWinAbs) return null;
  const kind = documentKindForPath(trimmed);
  if (!kind) return null;
  const name = basenameOfPath(trimmed);
  if (!name || name === "." || name === "..") return null;
  return { path: trimmed, kind, name };
}

/** Whether the answer already shows this path as a chip in the middle of the text. */
export function isInlineChip(text: string, path: string): boolean {
  return text.includes(`\`${path}\``) || text.includes(`](${path})`);
}

/**
 * Extract absolute POSIX and Windows `.pdf` / `.md` / `.markdown` paths from
 * assistant text (both backtick-quoted paths with spaces and bare paths),
 * ignoring URLs and relative paths.
 */
export function extractDocumentPaths(text: string): ExtractedDocumentPath[] {
  const candidates: { index: number; item: ExtractedDocumentPath }[] = [];
  const add = (candidate: string, index: number) => {
    const parsed = parseAbsoluteDocumentPath(candidate);
    if (!parsed) return;
    candidates.push({ index, item: parsed });
  };

  // 1. Backtick-quoted spans (can contain spaces cleanly).
  const backtickRe = /`([^`\r\n]+)`/g;
  for (const match of text.matchAll(backtickRe)) {
    add(match[1], match.index ?? 0);
  }

  // 2. Markdown link destinations `[label](path)`.
  const linkRe = /\]\(([^)\r\n]+)\)/g;
  for (const match of text.matchAll(linkRe)) {
    add(match[1], match.index ?? 0);
  }

  // 3. Bare absolute POSIX or Windows paths ending in .pdf / .md / .markdown.
  // Avoid matching paths inside URLs by checking the char before the match.
  const bareRe =
    /(?:^|[\s([{"'<>])((?:\/[^\s`"'<>()[\]]+|[a-zA-Z]:[\\/][^\s`"'<>()[\]]+)\.(?:pdf|markdown|md))(?=$|[\s.,;:!?)\]}"'<>])/gi;
  for (const match of text.matchAll(bareRe)) {
    add(match[1], match.index ?? 0);
  }

  candidates.sort((a, b) => a.index - b.index);
  const found: ExtractedDocumentPath[] = [];
  const seen = new Set<string>();
  for (const { item } of candidates) {
    if (seen.has(item.path)) continue;
    seen.add(item.path);
    found.push(item);
  }
  return found;
}

/**
 * Split streaming markdown into completed top-level blocks and the active tail,
 * respecting fenced code blocks (` ``` ` / `~~~`) so completed blocks parse once
 * and stay memoized even in very long answers.
 */
export function splitMarkdownBlocks(markdown: string): { stable: string[]; tail: string } {
  if (!markdown) return { stable: [], tail: "" };
  const lines = markdown.split("\n");
  const blocks: string[] = [];
  let current: string[] = [];
  let fenceChar: string | null = null;
  let fenceLen = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    const fenceMatch = /^\s*(`{3,}|~{3,})/.exec(line);
    if (fenceMatch) {
      const marker = fenceMatch[1];
      if (fenceChar === null) {
        fenceChar = marker[0];
        fenceLen = marker.length;
      } else if (marker[0] === fenceChar && marker.length >= fenceLen && /^\s*(`{3,}|~{3,})\s*$/.test(line)) {
        fenceChar = null;
        fenceLen = 0;
      }
      current.push(line);
      continue;
    }

    if (fenceChar === null && line.trim() === "") {
      if (current.length > 0) {
        blocks.push(current.join("\n"));
        current = [];
      }
      continue;
    }

    current.push(line);
  }

  if (current.length > 0) {
    blocks.push(current.join("\n"));
  }

  if (blocks.length === 0) return { stable: [], tail: "" };
  const tail = blocks.pop()!;
  return { stable: blocks, tail };
}

export interface MascotStateInput {
  chatOpen: boolean;
  running: boolean;
  activeToolRunning: boolean;
  hasError: boolean;
  hasActiveLiveJob: boolean;
  justFinishedOk: boolean;
}

/** Resolve the mascot's expression across the six chat/app states. */
export function resolveMascotState(input: MascotStateInput): MascotExpression {
  if (input.activeToolRunning || input.hasActiveLiveJob) return "working";
  if (input.running) return "thinking";
  if (input.hasError) return "worried";
  if (input.justFinishedOk) return "happy";
  if (input.chatOpen) return "listening";
  return "resting";
}
