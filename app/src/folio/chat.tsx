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
  type AgentContext,
  type AgentId,
  type AgentInfo,
  type OpenDocumentContext,
} from "./agent-api";
import {
  AGENT_DISPLAY_NAMES,
  CHAT_HISTORY_STORAGE_KEY,
  CHAT_PRIVACY_SEEN_KEY,
  applyAgentEvent,
  attachChatOutputs,
  buildConversationRecap,
  createChatSession,
  createInitialChatState,
  deleteChatFromState,
  deserializeChats,
  markRunningTurnStopped,
  pruneHistory,
  resolveMascotState,
  selectDefaultAgent,
  serializeChats,
  startChatTurn,
  switchChatAgent,
  type ChatSession,
  type ChatState,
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
  unreadReplies: number;
  focusComposerSeq: number;

  sendMessage: (overrideText?: string) => Promise<void>;
  stopTurn: () => Promise<void>;
  /** Open the chat panel with `path` attached and ready for a question. */
  askFolioWithFile: (path: string, initialPrompt?: string) => void;
  /** Called by live events when a chat-origin CLI job finishes with output files. */
  recordChatJobOutputs: (paths: readonly string[]) => void;
  /** Called by live events to indicate an active external CLI/chat job. */
  setHasActiveLiveJob: (active: boolean) => void;
}

const ChatContext = createContext<ChatContextValue | null>(null);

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
  const { playSound } = useFolio();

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
  const [unreadReplies, setUnreadReplies] = useState(0);
  const [focusComposerSeq, setFocusComposerSeq] = useState(0);

  const stateRef = useRef(state);
  stateRef.current = state;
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

  // Persist up to 20 latest chats locally.
  useEffect(() => {
    try {
      localStorage.setItem(CHAT_HISTORY_STORAGE_KEY, serializeChats(state.chats));
    } catch {
      // Storage quota or private browsing; keep in-memory state working.
    }
  }, [state.chats]);

  // Clear unread indicator whenever the user opens the chat.
  useEffect(() => {
    if (chatOpen) setUnreadReplies(0);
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
        setState((prev) => {
          const active = prev.chats.find((c) => c.id === prev.activeChatId);
          if (!active || active.messages.length > 0 || active.agent === chosen) return prev;
          return {
            ...prev,
            chats: prev.chats.map((c) =>
              c.id === active.id ? { ...c, agent: chosen } : c,
            ),
          };
        });
      }
    } catch {
      // Outside Tauri or backend unavailable; keep current list.
    } finally {
      setLoadingAgents(false);
    }
  }, []);

  const loadedAgentsRef = useRef(false);
  useEffect(() => {
    if (loadedAgentsRef.current) return;
    loadedAgentsRef.current = true;
    void loadAgents(false);
  }, [loadAgents]);

  const refreshAgents = useCallback(async () => {
    await loadAgents(true);
  }, [loadAgents]);

  // Open document visible to the user (side panel takes priority over full-page reader).
  const openDocument = useMemo<OpenDocumentContext | null>(() => {
    if (panelDoc) {
      return panelDoc.kind === "pdf"
        ? { kind: "pdf", path: panelDoc.path, page: panelDoc.page }
        : { kind: "note", path: panelDoc.path };
    }
    if (view === "tool:pdf-reader" && fullPagePdf) {
      return { kind: "pdf", path: fullPagePdf.path, page: fullPagePdf.page };
    }
    if (view === "tool:markdown-reader" && fullPageNote) {
      return { kind: "note", path: fullPageNote };
    }
    return null;
  }, [fullPageNote, fullPagePdf, panelDoc, view]);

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
      setPreference("preferredAgent", agentId);
      const info = agentsRef.current.find((a) => a.id === agentId);
      const name = info?.name ?? AGENT_DISPLAY_NAMES[agentId];
      setState((prev) => ({
        ...prev,
        chats: prev.chats.map((chat) =>
          chat.id === prev.activeChatId ? switchChatAgent(chat, agentId, name) : chat,
        ),
      }));
    },
    [setPreference],
  );

  const newChat = useCallback(() => {
    const defaultAgent =
      selectDefaultAgent(agentsRef.current, preferredAgentRef.current) ??
      stateRef.current.chats[0]?.agent ??
      "claude";
    const fresh = createChatSession(defaultAgent);
    setState((prev) => ({
      ...prev,
      chats: pruneHistory([fresh, ...prev.chats]),
      activeChatId: fresh.id,
    }));
    setAttachments([]);
    setDraft("");
    setFocusComposerSeq((n) => n + 1);
  }, []);

  const switchChat = useCallback((chatId: string) => {
    setState((prev) =>
      prev.chats.some((c) => c.id === chatId) ? { ...prev, activeChatId: chatId } : prev,
    );
  }, []);

  const deleteChat = useCallback((chatId: string) => {
    const running = stateRef.current.runningTurn;
    if (running && running.chatId === chatId) {
      void agentStop(chatId).catch(() => {});
    }
    const fallbackAgent =
      selectDefaultAgent(agentsRef.current, preferredAgentRef.current) ?? "claude";
    setState((prev) => deleteChatFromState(prev, chatId, fallbackAgent));
  }, []);

  const clearAllChats = useCallback(() => {
    const running = stateRef.current.runningTurn;
    if (running) {
      void agentStop(running.chatId).catch(() => {});
    }
    const fallbackAgent =
      selectDefaultAgent(agentsRef.current, preferredAgentRef.current) ?? "claude";
    const fresh = createChatSession(fallbackAgent);
    setState({
      chats: [fresh],
      activeChatId: fresh.id,
      runningTurn: null,
    });
    setAttachments([]);
  }, []);

  const addAttachments = useCallback((paths: string[]) => {
    const clean = paths.map((p) => p.trim()).filter(Boolean);
    if (clean.length === 0) return;
    setAttachments((prev) => Array.from(new Set([...prev, ...clean])));
  }, []);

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

  const recordChatJobOutputs = useCallback((paths: readonly string[]) => {
    setState((prev) => attachChatOutputs(prev, paths));
  }, []);

  const stopTurn = useCallback(async () => {
    const running = stateRef.current.runningTurn;
    if (!running) return;
    try {
      await agentStop(running.chatId);
    } catch {
      // Still clear local streaming state so the composer unlocks.
    }
    setState((prev) => markRunningTurnStopped(prev));
  }, []);

  const retryLostSession = useCallback(async () => {
    const running = stateRef.current.runningTurn;
    if (!running) return;
    const chat = stateRef.current.chats.find((c) => c.id === running.chatId);
    if (!chat) return;
    const priorMessages = chat.messages.filter(
      (m) => m.id !== running.assistantMessageId,
    );
    const recap = buildConversationRecap(priorMessages.slice(0, -1));
    const promptText = recap ? `${recap}\n\n${running.originalText}` : running.originalText;
    try {
      const turn = await agentSend({
        chatId: chat.id,
        agent: chat.agent,
        text: promptText,
        context: running.originalContext,
        attachments: running.originalAttachments,
        sessionId: null,
      });
      setState((prev) =>
        startChatTurn(prev, {
          chatId: chat.id,
          turn,
          text: running.originalText,
          context: running.originalContext,
          attachments: running.originalAttachments,
          usedSessionId: null,
          retriedLostSession: true,
          reuseAssistantMessageId: running.assistantMessageId,
          noticeText:
            "A sessão anterior não estava mais disponível; continuei em uma conversa nova com um resumo do que falamos.",
        }),
      );
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      setState((prev) =>
        applyAgentEvent(prev, {
          chatId: running.chatId,
          turn: running.turn,
          type: "error",
          code: "failed",
          detail,
        }).state,
      );
    }
  }, []);

  const triggerHappyMoment = useCallback(() => {
    setJustFinishedOk(true);
    if (happyTimerRef.current !== null) window.clearTimeout(happyTimerRef.current);
    happyTimerRef.current = window.setTimeout(() => {
      setJustFinishedOk(false);
      happyTimerRef.current = null;
    }, 4500);
  }, []);

  useEffect(() => {
    return () => {
      if (happyTimerRef.current !== null) window.clearTimeout(happyTimerRef.current);
    };
  }, []);

  // Subscribe to streaming agent-event payloads from Tauri.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onAgentEvent((event) => {
      let shouldRetryLost = false;
      let finishedInfo: { denied: boolean; hadError: boolean; hadText: boolean } | undefined;

      setState((prev) => {
        const result = applyAgentEvent(prev, event);
        if (result.sessionLost) shouldRetryLost = true;
        if (result.finished) finishedInfo = result.finished;
        return result.state;
      });

      if (shouldRetryLost) {
        void retryLostSession();
        return;
      }

      if (finishedInfo) {
        const { denied, hadError, hadText } = finishedInfo;
        if (hadError || denied) {
          playSound("error");
        } else if (hadText) {
          triggerHappyMoment();
          playSound("message");
          if (!chatOpenRef.current) {
            setUnreadReplies((n) => n + 1);
          }
        }
      }
    })
      .then((fn) => (cancelled ? fn() : (unlisten = fn)))
      .catch(() => {});

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [playSound, retryLostSession, triggerHappyMoment]);

  const sendMessage = useCallback(
    async (overrideText?: string) => {
      const rawText = (overrideText ?? draft).trim();
      if (!rawText) return;
      if (stateRef.current.runningTurn) return;

      const chat =
        stateRef.current.chats.find((c) => c.id === stateRef.current.activeChatId) ??
        stateRef.current.chats[0];
      if (!chat) return;

      if (!privacyNoticeSeen) {
        dismissPrivacyNotice();
      }

      const currentTool = view.startsWith("tool:") ? view.slice("tool:".length) : view;
      const context: AgentContext = {
        currentTool,
        destination: destinationPath(config.vault, config.folder),
        openDocument: openDocumentIncluded ? openDocument : null,
      };
      // Deduplicate attachments against the open document if already shared in context.
      const dedupedAttachments = attachments.filter(
        (path) => !(context.openDocument && context.openDocument.path === path),
      );

      const textToSend = chat.pendingRecap
        ? `${chat.pendingRecap}\n\n${rawText}`
        : rawText;

      if (overrideText === undefined) setDraft("");
      setAttachments([]);

      try {
        const turn = await agentSend({
          chatId: chat.id,
          agent: chat.agent,
          text: textToSend,
          context,
          attachments: dedupedAttachments,
          sessionId: chat.sessionId,
        });
        setState((prev) =>
          startChatTurn(prev, {
            chatId: chat.id,
            turn,
            text: rawText,
            context,
            attachments: dedupedAttachments,
            usedSessionId: chat.sessionId,
          }),
        );
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        const turn = Date.now();
        setState((prev) => {
          const started = startChatTurn(prev, {
            chatId: chat.id,
            turn,
            text: rawText,
            context,
            attachments: dedupedAttachments,
          });
          return applyAgentEvent(started, {
            chatId: chat.id,
            turn,
            type: "error",
            code: "failed",
            detail,
          }).state;
        });
        playSound("error");
      }
    },
    [
      attachments,
      config.folder,
      config.vault,
      dismissPrivacyNotice,
      draft,
      openDocument,
      openDocumentIncluded,
      playSound,
      privacyNoticeSeen,
      view,
    ],
  );

  const isRunning = state.runningTurn !== null;

  const activeToolRunning = useMemo(() => {
    const running = state.runningTurn;
    if (!running) return false;
    const chat = state.chats.find((c) => c.id === running.chatId);
    const msg = chat?.messages.find((m) => m.id === running.assistantMessageId);
    return Boolean(msg?.tools?.some((t) => t.status === "running"));
  }, [state.chats, state.runningTurn]);

  const latestHasError = useMemo(() => {
    const last = activeChat?.messages.at(-1);
    return Boolean(last && (last.error || last.denied));
  }, [activeChat]);

  const mascotState = useMemo<MascotExpression>(
    () =>
      resolveMascotState({
        chatOpen,
        running: isRunning,
        activeToolRunning,
        hasError: latestHasError,
        hasActiveLiveJob,
        justFinishedOk,
      }),
    [activeToolRunning, chatOpen, hasActiveLiveJob, isRunning, justFinishedOk, latestHasError],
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
      unreadReplies,
      focusComposerSeq,
      sendMessage,
      stopTurn,
      askFolioWithFile,
      recordChatJobOutputs,
      setHasActiveLiveJob,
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
      unreadReplies,
      focusComposerSeq,
      sendMessage,
      stopTurn,
      askFolioWithFile,
      recordChatJobOutputs,
      setHasActiveLiveJob,
    ],
  );

  return <ChatContext.Provider value={value}>{children}</ChatContext.Provider>;
}

export function useChat(): ChatContextValue {
  const ctx = useContext(ChatContext);
  if (!ctx) throw new Error("useChat must be used inside ChatProvider");
  return ctx;
}
