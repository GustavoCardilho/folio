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

import { useConfig } from "@/app/config";
import { useNavigation } from "@/app/navigation";
import { usePanel } from "@/panel/panel";
import { usePreferences } from "@/settings/preferences";
import { useReader } from "@/tools/markdown-reader/reader";
import { usePdfReader } from "@/tools/pdf-reader/reader";
import {
  agentList,
  agentSend,
  agentStop,
  onAgentEvent,
  type AgentEvent,
  type AgentId,
  type AgentInfo,
  type OpenDocumentContext,
} from "./agent-api";
import {
  AGENT_DISPLAY_NAMES,
  CHAT_HISTORY_STORAGE_KEY,
  CHAT_PRIVACY_SEEN_KEY,
  basenameOfPath,
  applyAgentEvent,
  attachChatOutputs,
  buildConversationRecap,
  confirmTurn,
  createChatSession,
  createInitialChatState,
  deleteChatFromState,
  deserializeChats,
  documentKindForPath,
  markRunningTurnStopped,
  openChatFromAnswer,
  openNewChat,
  recapForNextTurn,
  resolveMascotState,
  selectDefaultAgent,
  serializeChats,
  startChatTurn,
  switchChatAgent,
  type AnswerToContinue,
  type ChatSession,
  type ChatState,
  type StartTurnInput,
} from "./chat-logic";
import type { MascotExpression } from "./feed";
import { useFolio } from "./folio";

export interface ChatContextValue {
  agents: AgentInfo[];
  loadingAgents: boolean;
  refreshAgents: () => Promise<void>;
  selectedAgentId: AgentId | null;
  selectedAgent: AgentInfo | undefined;
  selectAgent: (agentId: AgentId) => void;

  chats: ChatSession[];
  activeChat: ChatSession;
  newChat: () => void;
  switchChat: (chatId: string) => void;
  deleteChat: (chatId: string) => void;
  clearAllChats: () => void;

  draft: string;
  setDraft: (value: string) => void;
  attachments: string[];
  addAttachments: (paths: string[]) => void;
  removeAttachment: (path: string) => void;

  openDocument: OpenDocumentContext | null;
  openDocumentIncluded: boolean;
  excludeOpenDocument: () => void;
  restoreOpenDocument: () => void;

  privacyNoticeSeen: boolean;
  dismissPrivacyNotice: () => void;

  isRunning: boolean;
  mascotState: MascotExpression;
  focusComposerSeq: number;

  sendMessage: (overrideText?: string) => Promise<void>;
  stopTurn: () => Promise<void>;
  /** Send again the question a failed answer belongs to, with the same files. */
  retryMessage: (assistantMessageId: string) => void;
}

/** What changes a few times per turn, never per streamed word. */
export interface ChatStatusValue {
  isRunning: boolean;
  mascotState: MascotExpression;
  unreadReplies: number;
}

/** Callbacks that never change, so pages using them do not follow the stream. */
export interface ChatActionsValue {
  /** Open the chat panel with `path` attached and ready for a question. */
  askFolioWithFile: (path: string, initialPrompt?: string) => void;
  /** Open the chat on an answer a rule got, ready for the next question. */
  continueFromAnswer: (from: AnswerToContinue) => void;
  /** Called by live events when a chat-origin CLI job finishes with output files. */
  recordChatJobOutputs: (paths: readonly string[]) => void;
  /** Called by the PDF viewers, so questions go with the page the user sees. */
  reportVisiblePage: (path: string, page: number) => void;
  /** Called by live events to indicate an active external CLI/chat job. */
  setHasActiveLiveJob: (active: boolean) => void;
}

const ChatContext = createContext<ChatContextValue | null>(null);
const ChatStatusContext = createContext<ChatStatusValue | null>(null);
const ChatActionsContext = createContext<ChatActionsValue | null>(null);

/** Streamed text reaches the screen at most this often. */
const STREAM_FRAME_MS = 40;
/** While an answer streams, chats are saved at most this often. */
const SAVE_WHILE_RUNNING_MS = 3_000;
const HAPPY_MS = 4_500;

const LOST_SESSION_NOTICE =
  "O agente não achou mais a nossa conversa anterior. Continuei em uma nova, com um resumo do que já falamos.";

interface TurnInput extends Omit<StartTurnInput, "turn" | "now"> {
  /** What the agent receives; `text` is what the chat shows. */
  prompt: string;
}

function errorDetail(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function loadStoredChats(): ChatSession[] {
  try {
    return deserializeChats(localStorage.getItem(CHAT_HISTORY_STORAGE_KEY));
  } catch {
    return [];
  }
}

function loadPrivacySeen(): boolean {
  try {
    return localStorage.getItem(CHAT_PRIVACY_SEEN_KEY) === "1";
  } catch {
    return false;
  }
}

function destinationPath(vault: string | null, folder: string): string | null {
  if (!vault) return null;
  const sep = vault.includes("\\") && !vault.includes("/") ? "\\" : "/";
  return `${vault.replace(/[\\/]+$/, "")}${sep}${folder}`;
}

/**
 * Holds Folio chat state above navigation so conversations, active streams,
 * attachments, agent choice and drafts survive every page switch.
 */
export function ChatProvider({ children }: { children: ReactNode }) {
  const { preferences, setPreference } = usePreferences();
  const { config } = useConfig();
  const { view } = useNavigation();
  const { document: panelDoc, chatOpen, setChatOpen } = usePanel();
  const { notePath: fullPageNote } = useReader();
  const { active: fullPagePdf } = usePdfReader();
  const { say, playSound } = useFolio();

  const [agents, setAgents] = useState<AgentInfo[]>([]);
  const [loadingAgents, setLoadingAgents] = useState(true);
  const [state, setState] = useState<ChatState>(() =>
    createInitialChatState(preferences.preferredAgent ?? "claude", Date.now(), loadStoredChats()),
  );
  const [draft, setDraft] = useState("");
  const [attachments, setAttachments] = useState<string[]>([]);
  const [excludedDocKey, setExcludedDocKey] = useState<string | null>(null);
  const [privacyNoticeSeen, setPrivacyNoticeSeen] = useState<boolean>(loadPrivacySeen);
  const [hasActiveLiveJob, setHasActiveLiveJob] = useState(false);
  const [justFinishedOk, setJustFinishedOk] = useState(false);
  /** An answer failed and the user has not moved on from it yet. */
  const [hasProblem, setHasProblem] = useState(false);
  const [unreadReplies, setUnreadReplies] = useState(0);
  const [focusComposerSeq, setFocusComposerSeq] = useState(0);

  // The store. Agent events arrive faster than React renders, and each one
  // builds on the one before, so the ref is the truth and `state` its picture.
  const stateRef = useRef(state);
  const frameRef = useRef<number | null>(null);
  const commit = useCallback((next: ChatState, nextFrame = false) => {
    stateRef.current = next;
    if (nextFrame) {
      frameRef.current ??= window.setTimeout(() => {
        frameRef.current = null;
        setState(stateRef.current);
      }, STREAM_FRAME_MS);
      return;
    }
    if (frameRef.current !== null) window.clearTimeout(frameRef.current);
    frameRef.current = null;
    setState(next);
  }, []);
  const agentsRef = useRef(agents);
  agentsRef.current = agents;
  const chatOpenRef = useRef(chatOpen);
  chatOpenRef.current = chatOpen;
  const preferredAgentRef = useRef(preferences.preferredAgent);
  preferredAgentRef.current = preferences.preferredAgent;
  const happyTimerRef = useRef<number | null>(null);

  const activeChat = useMemo(
    () => state.chats.find((c) => c.id === state.activeChatId) ?? state.chats[0],
    [state.activeChatId, state.chats],
  );

  // Persist up to 20 latest chats locally. Writing them all is slow, so a
  // streaming answer is only saved now and then, and once it ends.
  const saveTimerRef = useRef<number | null>(null);
  useEffect(() => {
    const save = () => {
      saveTimerRef.current = null;
      try {
        localStorage.setItem(CHAT_HISTORY_STORAGE_KEY, serializeChats(stateRef.current.chats));
      } catch {
        // Storage quota or private browsing; keep in-memory state working.
      }
    };
    if (state.runningTurn) {
      saveTimerRef.current ??= window.setTimeout(save, SAVE_WHILE_RUNNING_MS);
      return;
    }
    if (saveTimerRef.current !== null) window.clearTimeout(saveTimerRef.current);
    save();
  }, [state.chats, state.runningTurn]);

  // Clear unread indicator whenever the user opens the chat.
  useEffect(() => {
    if (!chatOpen) return;
    setUnreadReplies(0);
    // Closing the chat again means the problem was seen.
    return () => setHasProblem(false);
  }, [chatOpen]);

  // Global Ctrl+J / Cmd+J shortcut to open or close the Folio chat column.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "j") {
        event.preventDefault();
        setChatOpen(!chatOpenRef.current);
        playSound("toggle");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [playSound, setChatOpen]);

  const loadAgents = useCallback(async (refresh: boolean) => {
    setLoadingAgents(true);
    try {
      const list = await agentList(refresh);
      setAgents(list);
      const chosen = selectDefaultAgent(list, preferredAgentRef.current);
      if (chosen) {
        // Align an empty initial chat with the default ready agent.
        const now = stateRef.current;
        const active = now.chats.find((c) => c.id === now.activeChatId);
        if (active && active.messages.length === 0 && active.agent !== chosen) {
          commit({
            ...now,
            chats: now.chats.map((c) => (c.id === active.id ? { ...c, agent: chosen } : c)),
          });
        }
      }
    } catch {
      // Outside Tauri or backend unavailable; keep current list.
    } finally {
      setLoadingAgents(false);
    }
  }, [commit]);

  const loadedAgentsRef = useRef(false);
  useEffect(() => {
    if (loadedAgentsRef.current) return;
    loadedAgentsRef.current = true;
    void loadAgents(false);
  }, [loadAgents]);

  const refreshAgents = useCallback(async () => {
    await loadAgents(true);
  }, [loadAgents]);

  const [visiblePage, setVisiblePage] = useState<{ path: string; page: number } | null>(null);
  const reportVisiblePage = useCallback((path: string, page: number) => {
    setVisiblePage({ path, page });
  }, []);

  // Open document visible to the user (side panel takes priority over full-page reader).
  const openDocument = useMemo<OpenDocumentContext | null>(() => {
    const pageOf = (path: string, opened?: number) =>
      visiblePage?.path === path ? visiblePage.page : opened;
    if (panelDoc) {
      return panelDoc.kind === "pdf"
        ? { kind: "pdf", path: panelDoc.path, page: pageOf(panelDoc.path, panelDoc.page) }
        : { kind: "note", path: panelDoc.path };
    }
    if (view === "tool:pdf-reader" && fullPagePdf) {
      return { kind: "pdf", path: fullPagePdf.path, page: pageOf(fullPagePdf.path, fullPagePdf.page) };
    }
    if (view === "tool:markdown-reader" && fullPageNote) {
      return { kind: "note", path: fullPageNote };
    }
    return null;
  }, [fullPageNote, fullPagePdf, panelDoc, view, visiblePage]);

  const openDocumentKey = openDocument
    ? `${openDocument.kind}:${openDocument.path}`
    : null;
  const openDocumentIncluded =
    openDocument !== null && openDocumentKey !== excludedDocKey;

  // Reset manual exclusion when the user opens a different document.
  useEffect(() => {
    if (excludedDocKey && excludedDocKey !== openDocumentKey) {
      setExcludedDocKey(null);
    }
  }, [excludedDocKey, openDocumentKey]);

  const excludeOpenDocument = useCallback(() => {
    if (openDocumentKey) setExcludedDocKey(openDocumentKey);
  }, [openDocumentKey]);

  const restoreOpenDocument = useCallback(() => {
    setExcludedDocKey(null);
  }, []);

  const dismissPrivacyNotice = useCallback(() => {
    setPrivacyNoticeSeen(true);
    try {
      localStorage.setItem(CHAT_PRIVACY_SEEN_KEY, "1");
    } catch {}
  }, []);

  const selectedAgentId: AgentId | null = useMemo(() => {
    if (activeChat) return activeChat.agent;
    return selectDefaultAgent(agents, preferences.preferredAgent);
  }, [activeChat, agents, preferences.preferredAgent]);

  const selectedAgent = useMemo(
    () => agents.find((a) => a.id === selectedAgentId),
    [agents, selectedAgentId],
  );

  const selectAgent = useCallback(
    (agentId: AgentId) => {
      const now = stateRef.current;
      // The running answer belongs to the agent that started it.
      if (now.runningTurn?.chatId === now.activeChatId) return;
      setPreference("preferredAgent", agentId);
      const info = agentsRef.current.find((a) => a.id === agentId);
      const name = info?.name ?? AGENT_DISPLAY_NAMES[agentId];
      setHasProblem(false);
      commit({
        ...now,
        chats: now.chats.map((chat) =>
          chat.id === now.activeChatId ? switchChatAgent(chat, agentId, name) : chat,
        ),
      });
    },
    [commit, setPreference],
  );

  const newChat = useCallback(() => {
    const defaultAgent =
      selectDefaultAgent(agentsRef.current, preferredAgentRef.current) ??
      stateRef.current.chats[0]?.agent ??
      "claude";
    commit(openNewChat(stateRef.current, defaultAgent));
    setHasProblem(false);
    setAttachments([]);
    setDraft("");
    setFocusComposerSeq((n) => n + 1);
  }, [commit]);

  const switchChat = useCallback((chatId: string) => {
    const now = stateRef.current;
    if (!now.chats.some((c) => c.id === chatId)) return;
    setHasProblem(false);
    commit({ ...now, activeChatId: chatId });
  }, [commit]);

  const deleteChat = useCallback((chatId: string) => {
    const running = stateRef.current.runningTurn;
    if (running && running.chatId === chatId) {
      void agentStop(chatId).catch(() => {});
    }
    const fallbackAgent =
      selectDefaultAgent(agentsRef.current, preferredAgentRef.current) ?? "claude";
    commit(deleteChatFromState(stateRef.current, chatId, fallbackAgent));
    setHasProblem(false);
  }, [commit]);

  const clearAllChats = useCallback(() => {
    const running = stateRef.current.runningTurn;
    if (running) {
      void agentStop(running.chatId).catch(() => {});
    }
    const fallbackAgent =
      selectDefaultAgent(agentsRef.current, preferredAgentRef.current) ?? "claude";
    const fresh = createChatSession(fallbackAgent);
    commit({ chats: [fresh], activeChatId: fresh.id, runningTurn: null });
    setHasProblem(false);
    setAttachments([]);
  }, [commit]);

  const addAttachments = useCallback((paths: string[]) => {
    const documents = paths.filter((path) => documentKindForPath(path) !== null);
    if (documents.length < paths.length) {
      const ignored = paths.filter((path) => documentKindForPath(path) === null);
      say({
        tone: "warning",
        text: "Aqui eu só consigo anexar PDFs e notas em Markdown.",
        detail: ignored.map(basenameOfPath).join(", "),
      });
    }
    if (documents.length === 0) return;
    setAttachments((prev) => Array.from(new Set([...prev, ...documents])));
  }, [say]);

  const removeAttachment = useCallback((path: string) => {
    setAttachments((prev) => prev.filter((p) => p !== path));
  }, []);

  const askFolioWithFile = useCallback(
    (path: string, initialPrompt?: string) => {
      const trimmed = path.trim();
      if (trimmed) {
        setAttachments((prev) => (prev.includes(trimmed) ? prev : [...prev, trimmed]));
      }
      if (initialPrompt) setDraft(initialPrompt);
      setChatOpen(true);
      setFocusComposerSeq((n) => n + 1);
      playSound("click");
    },
    [playSound, setChatOpen],
  );

  const continueFromAnswer = useCallback(
    (from: AnswerToContinue) => {
      commit(openChatFromAnswer(stateRef.current, from));
      setHasProblem(false);
      setDraft("");
      // The agent may only read the files that go with a question.
      setAttachments([...new Set([...from.files, ...from.outputs])]);
      setChatOpen(true);
      setFocusComposerSeq((n) => n + 1);
      playSound("click");
    },
    [commit, playSound, setChatOpen],
  );

  const recordChatJobOutputs = useCallback((paths: readonly string[]) => {
    commit(attachChatOutputs(stateRef.current, paths));
  }, [commit]);

  const stopTurn = useCallback(async () => {
    const running = stateRef.current.runningTurn;
    if (!running) return;
    commit(markRunningTurnStopped(stateRef.current));
    // Fails only when the turn already ended by itself.
    await agentStop(running.chatId).catch(() => {});
  }, [commit]);

  const triggerHappyMoment = useCallback(() => {
    setJustFinishedOk(true);
    if (happyTimerRef.current !== null) window.clearTimeout(happyTimerRef.current);
    happyTimerRef.current = window.setTimeout(() => {
      setJustFinishedOk(false);
      happyTimerRef.current = null;
    }, HAPPY_MS);
  }, []);

  useEffect(() => {
    return () => {
      if (happyTimerRef.current !== null) window.clearTimeout(happyTimerRef.current);
    };
  }, []);

  /** Events that came before `agentSend` told the number of their turn. */
  const earlyEventsRef = useRef<AgentEvent[]>([]);
  const handleEventRef = useRef<(event: AgentEvent) => void>(() => {});

  const runTurn = useCallback(
    async ({ prompt, ...input }: TurnInput) => {
      earlyEventsRef.current = [];
      const started = startChatTurn(stateRef.current, { ...input, turn: null });
      commit(started);
      const answerId = started.runningTurn?.assistantMessageId;
      const chat = started.chats.find((c) => c.id === input.chatId);
      if (!answerId || !chat) return;
      const stillWaiting = () =>
        stateRef.current.runningTurn?.assistantMessageId === answerId;

      let turn: number;
      let failure: string | null = null;
      try {
        turn = await agentSend({
          chatId: chat.id,
          agent: chat.agent,
          text: prompt,
          context: input.context,
          attachments: input.attachments,
          sessionId: input.usedSessionId ?? null,
        });
      } catch (err) {
        turn = -1;
        failure = errorDetail(err);
      }

      if (!stillWaiting()) {
        // Stopped or deleted meanwhile. A newer turn of the same chat already replaced it.
        if (failure === null && stateRef.current.runningTurn?.chatId !== chat.id) {
          await agentStop(chat.id).catch(() => {});
        }
        return;
      }

      commit(confirmTurn(stateRef.current, answerId, turn));
      const early = earlyEventsRef.current;
      earlyEventsRef.current = [];
      if (failure !== null) {
        handleEventRef.current({
          chatId: chat.id,
          turn,
          type: "error",
          code: "failed",
          detail: failure,
        });
        return;
      }
      for (const event of early) handleEventRef.current(event);
    },
    [commit],
  );

  const handleAgentEvent = useCallback(
    (event: AgentEvent) => {
      const running = stateRef.current.runningTurn;
      if (!running || running.chatId !== event.chatId) return;
      if (running.turn === null) {
        earlyEventsRef.current.push(event);
        return;
      }
      const result = applyAgentEvent(stateRef.current, event);
      if (result.state === stateRef.current) return;

      if (result.sessionLost) {
        const chat = result.state.chats.find((c) => c.id === running.chatId);
        const answer =
          chat?.messages.findIndex((m) => m.id === running.assistantMessageId) ?? -1;
        const recap = buildConversationRecap(
          chat?.messages.slice(0, Math.max(0, answer - 1)) ?? [],
        );
        commit(result.state);
        void runTurn({
          chatId: running.chatId,
          prompt: recap ? `${recap}\n\n${running.originalText}` : running.originalText,
          text: running.originalText,
          context: running.originalContext,
          attachments: running.originalAttachments,
          usedSessionId: null,
          retriedLostSession: true,
          reuseAssistantMessageId: running.assistantMessageId,
          noticeText: LOST_SESSION_NOTICE,
        });
        return;
      }

      commit(result.state, event.type === "text");
      if (!result.finished) return;
      const { denied, hadError, hadText } = result.finished;
      if (!chatOpenRef.current) setUnreadReplies((n) => n + 1);
      if (hadError || denied) {
        setHasProblem(true);
        playSound("error");
      } else {
        if (hadText) triggerHappyMoment();
        playSound("message");
      }
    },
    [commit, playSound, runTurn, triggerHappyMoment],
  );
  handleEventRef.current = handleAgentEvent;

  // Subscribe to streaming agent-event payloads from Tauri.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onAgentEvent((event) => handleEventRef.current(event))
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const currentTool = view.startsWith("tool:") ? view.slice("tool:".length) : view;
  const destination = destinationPath(config.vault, config.folder);

  const ask = useCallback(
    async (text: string, files: string[], document: OpenDocumentContext | null) => {
      const now = stateRef.current;
      const chat = now.chats.find((c) => c.id === now.activeChatId);
      if (!chat || now.runningTurn) return;
      dismissPrivacyNotice();
      setHasProblem(false);
      const recap = recapForNextTurn(chat);
      await runTurn({
        chatId: chat.id,
        prompt: recap ? `${recap}\n\n${text}` : text,
        text,
        context: { currentTool, destination, openDocument: document },
        // The open document is already shared through the context.
        attachments: files.filter((path) => path !== document?.path),
        usedSessionId: chat.sessionId,
      });
    },
    [currentTool, destination, dismissPrivacyNotice, runTurn],
  );

  const sendMessage = useCallback(
    async (overrideText?: string) => {
      const text = (overrideText ?? draft).trim();
      if (!text || stateRef.current.runningTurn) return;
      if (overrideText === undefined) setDraft("");
      setAttachments([]);
      await ask(text, attachments, openDocumentIncluded ? openDocument : null);
    },
    [ask, attachments, draft, openDocument, openDocumentIncluded],
  );

  const retryMessage = useCallback(
    (assistantMessageId: string) => {
      const now = stateRef.current;
      const messages = now.chats.find((c) => c.id === now.activeChatId)?.messages ?? [];
      const index = messages.findIndex((m) => m.id === assistantMessageId);
      const question = messages
        .slice(0, Math.max(0, index))
        .reverse()
        .find((m) => m.role === "user");
      if (!question) return;
      void ask(question.text, question.attachments ?? [], question.openDocument ?? null);
    },
    [ask],
  );

  const isRunning = state.runningTurn !== null;

  const activeToolRunning = useMemo(() => {
    const running = state.runningTurn;
    if (!running) return false;
    const chat = state.chats.find((c) => c.id === running.chatId);
    const msg = chat?.messages.find((m) => m.id === running.assistantMessageId);
    return Boolean(msg?.tools?.some((t) => t.status === "running"));
  }, [state.chats, state.runningTurn]);

  const mascotState = useMemo<MascotExpression>(
    () =>
      resolveMascotState({
        chatOpen,
        running: isRunning,
        activeToolRunning,
        hasError: hasProblem,
        hasActiveLiveJob,
        justFinishedOk,
      }),
    [activeToolRunning, chatOpen, hasActiveLiveJob, isRunning, justFinishedOk, hasProblem],
  );

  const value = useMemo<ChatContextValue>(
    () => ({
      agents,
      loadingAgents,
      refreshAgents,
      selectedAgentId,
      selectedAgent,
      selectAgent,
      chats: state.chats,
      activeChat,
      newChat,
      switchChat,
      deleteChat,
      clearAllChats,
      draft,
      setDraft,
      attachments,
      addAttachments,
      removeAttachment,
      openDocument,
      openDocumentIncluded,
      excludeOpenDocument,
      restoreOpenDocument,
      privacyNoticeSeen,
      dismissPrivacyNotice,
      isRunning,
      mascotState,
      focusComposerSeq,
      sendMessage,
      stopTurn,
      retryMessage,
    }),
    [
      agents,
      loadingAgents,
      refreshAgents,
      selectedAgentId,
      selectedAgent,
      selectAgent,
      state.chats,
      activeChat,
      newChat,
      switchChat,
      deleteChat,
      clearAllChats,
      draft,
      attachments,
      addAttachments,
      removeAttachment,
      openDocument,
      openDocumentIncluded,
      excludeOpenDocument,
      restoreOpenDocument,
      privacyNoticeSeen,
      dismissPrivacyNotice,
      isRunning,
      mascotState,
      focusComposerSeq,
      sendMessage,
      stopTurn,
      retryMessage,
    ],
  );

  const status = useMemo<ChatStatusValue>(
    () => ({ isRunning, mascotState, unreadReplies }),
    [isRunning, mascotState, unreadReplies],
  );
  const actions = useMemo<ChatActionsValue>(
    () => ({
      askFolioWithFile,
      continueFromAnswer,
      recordChatJobOutputs,
      reportVisiblePage,
      setHasActiveLiveJob,
    }),
    [askFolioWithFile, continueFromAnswer, recordChatJobOutputs, reportVisiblePage],
  );

  return (
    <ChatActionsContext.Provider value={actions}>
      <ChatStatusContext.Provider value={status}>
        <ChatContext.Provider value={value}>{children}</ChatContext.Provider>
      </ChatStatusContext.Provider>
    </ChatActionsContext.Provider>
  );
}

export function useChatStatus(): ChatStatusValue {
  const ctx = useContext(ChatStatusContext);
  if (!ctx) throw new Error("useChatStatus must be used inside ChatProvider");
  return ctx;
}

export function useChatActions(): ChatActionsValue {
  const ctx = useContext(ChatActionsContext);
  if (!ctx) throw new Error("useChatActions must be used inside ChatProvider");
  return ctx;
}

/** Open the chat with a file attached, ready for a question about it. */
export function useAskFolio(): ChatActionsValue["askFolioWithFile"] {
  return useChatActions().askFolioWithFile;
}

/** The whole chat, streaming included: only for the chat panel. */
export function useChat(): ChatContextValue {
  const ctx = useContext(ChatContext);
  if (!ctx) throw new Error("useChat must be used inside ChatProvider");
  return ctx;
}
