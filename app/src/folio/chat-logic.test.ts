import { describe, expect, test } from "bun:test";

import type { AgentEvent, AgentInfo } from "./agent-api";
import {
  MAX_CHATS,
  applyAgentEvent,
  attachChatOutputs,
  buildConversationRecap,
  buildSuggestions,
  confirmTurn,
  createChatSession,
  createInitialChatState,
  deleteChatFromState,
  deriveChatTitle,
  deserializeChats,
  extractDocumentPaths,
  formatAgentError,
  formatUnsupportedReason,
  isInlineChip,
  isLostSessionError,
  markRunningTurnStopped,
  openChatFromAnswer,
  openNewChat,
  pruneHistory,
  recapForNextTurn,
  resolveMascotState,
  selectDefaultAgent,
  serializeChats,
  splitMarkdownBlocks,
  startChatTurn,
  switchChatAgent,
  type ChatMessage,
  type ChatSession,
} from "./chat-logic";

const AGENTS: AgentInfo[] = [
  {
    id: "claude",
    name: "Claude Code",
    state: "ready",
    version: "1.0.20",
    path: "/usr/bin/claude",
    loginCommand: "claude auth login",
    installHint: "https://claude.ai/code",
    reason: null,
  },
  {
    id: "codex",
    name: "Codex",
    state: "signed_out",
    version: "0.21.0",
    path: "/usr/bin/codex",
    loginCommand: "codex login",
    installHint: "npm i -g @openai/codex",
    reason: null,
  },
  {
    id: "agy",
    name: "Antigravity",
    state: "not_installed",
    version: null,
    path: null,
    loginCommand: "agy login",
    installHint: "https://antigravity.google",
    reason: null,
  },
];

describe("agent selection and error formatting", () => {
  test("prefers saved ready agent, otherwise picks first ready agent", () => {
    expect(selectDefaultAgent(AGENTS, "claude")).toBe("claude");
    expect(selectDefaultAgent(AGENTS, "codex")).toBe("claude");
    const allReady = AGENTS.map((a) => ({ ...a, state: "ready" as const }));
    expect(selectDefaultAgent(allReady, "codex")).toBe("codex");
    const noneReady = AGENTS.map((a) => ({ ...a, state: "not_installed" as const }));
    expect(selectDefaultAgent(noneReady, "agy")).toBe("agy");
    expect(selectDefaultAgent([], null)).toBeNull();
  });

  test("formats signed_out, limit, model, not_installed and failed with clear pt-BR ways out", () => {
    const readyAlt = [AGENTS[0]];
    const signedOut = formatAgentError("signed_out", "401 unauthorized", AGENTS[1], readyAlt);
    expect(signedOut.command).toBe("codex login");
    expect(signedOut.canSwitchAgent).toBe(true);

    const limit = formatAgentError("limit", "429 rate limit", AGENTS[0], [
      { ...AGENTS[1], state: "ready" },
    ]);
    expect(limit.message).toContain("Claude Code");
    expect(limit.canSwitchAgent).toBe(true);

    const model = formatAgentError("model", "model not found", AGENTS[0], []);
    expect(model.message.toLowerCase()).toContain("modelo");
    expect(model.canSwitchAgent).toBe(false);

    const missing = formatAgentError("not_installed", "missing", AGENTS[2], readyAlt);
    expect(missing.installHint).toBe("https://antigravity.google");
    expect(missing.canSwitchAgent).toBe(true);

    const failed = formatAgentError("failed", "boom", AGENTS[0], []);
    expect(failed.detail).toBe("boom");
  });

  test("translates known unsupported reasons to Portuguese", () => {
    expect(formatUnsupportedReason("limits not verified on Windows yet")).toContain("Windows");
    expect(formatUnsupportedReason("custom reason")).toBe("custom reason");
    expect(formatUnsupportedReason(null)).toBeTruthy();
  });
});

describe("history limits, deletion and persistence", () => {
  test("prunes history to the 20 latest chats ordered by updatedAt", () => {
    const chats: ChatSession[] = Array.from({ length: 25 }, (_, i) =>
      createChatSession("claude", i * 1000, `chat-${i}`),
    );
    const pruned = pruneHistory(chats);
    expect(pruned).toHaveLength(MAX_CHATS);
    expect(pruned[0].id).toBe("chat-24");
    expect(pruned[19].id).toBe("chat-5");
  });

  test("deleting active chat switches to the next or creates a fresh chat", () => {
    const c1 = createChatSession("claude", 1000, "c1");
    const c2 = createChatSession("codex", 2000, "c2");
    const state = { chats: [c2, c1], activeChatId: "c2", runningTurn: null };
    const afterFirst = deleteChatFromState(state, "c2", "claude", 3000);
    expect(afterFirst.chats.map((c) => c.id)).toEqual(["c1"]);
    expect(afterFirst.activeChatId).toBe("c1");

    const afterLast = deleteChatFromState(afterFirst, "c1", "claude", 4000);
    expect(afterLast.chats).toHaveLength(1);
    expect(afterLast.activeChatId).toBe(afterLast.chats[0].id);
    expect(afterLast.chats[0].messages).toHaveLength(0);
  });

  test("serialization strips streaming flags and tolerates corrupt JSON", () => {
    const base = createInitialChatState("claude", 100);
    const started = startChatTurn(base, {
      chatId: base.activeChatId,
      turn: 1,
      text: "Oi Folio",
      context: {},
      attachments: [],
      now: 200,
    });
    const raw = serializeChats(started.chats);
    const restored = deserializeChats(raw);
    expect(restored).toHaveLength(1);
    expect(restored[0].messages.some((m) => m.streaming)).toBe(false);
    expect(deserializeChats("not-json{")).toEqual([]);
  });

  test("derives concise chat title from first message", () => {
    expect(deriveChatTitle("   Resuma   este artigo\ncom foco nos resultados   ")).toBe(
      "Resuma este artigo com foco nos resultados",
    );
    expect(deriveChatTitle("a".repeat(120)).length).toBeLessThanOrEqual(64);
  });
});

describe("streaming events to state", () => {
  test("streams text deltas, updates tool steps in place, and saves sessionId on done", () => {
    const initial = createInitialChatState("claude", 1000);
    const chatId = initial.activeChatId;
    let state = startChatTurn(initial, {
      chatId,
      turn: 1,
      text: "Divida este PDF",
      context: {},
      attachments: ["/docs/a.pdf"],
      now: 1001,
    });

    const events: AgentEvent[] = [
      { chatId, turn: 1, type: "tool", id: "t1", label: "Dividindo PDF", status: "running" },
      { chatId, turn: 1, type: "tool", id: "t1", label: "Dividindo PDF", status: "done" },
      { chatId, turn: 1, type: "text", delta: "Pronto! " },
      { chatId, turn: 1, type: "text", delta: "Salvei em `/docs/a - páginas 1-2.pdf`." },
      { chatId, turn: 1, type: "done", sessionId: "sess-42", denied: false },
    ];

    let lastResult;
    for (const ev of events) {
      lastResult = applyAgentEvent(state, ev, 1010);
      state = lastResult.state;
    }

    expect(state.runningTurn).toBeNull();
    const chat = state.chats[0];
    expect(chat.sessionId).toBe("sess-42");
    expect(chat.title).toBe("Divida este PDF");
    const assistant = chat.messages[1];
    expect(assistant.streaming).toBe(false);
    expect(assistant.text).toBe("Pronto! Salvei em `/docs/a - páginas 1-2.pdf`.");
    expect(assistant.tools).toEqual([{ id: "t1", label: "Dividindo PDF", status: "done" }]);
    expect(lastResult?.finished).toEqual({ denied: false, hadError: false, hadText: true });
  });

  test("ignores events for stale turns or other chats", () => {
    const initial = createInitialChatState("claude", 1000);
    const chatId = initial.activeChatId;
    const state = startChatTurn(initial, {
      chatId,
      turn: 2,
      text: "Oi",
      context: {},
      attachments: [],
      now: 1001,
    });
    const res = applyAgentEvent(state, { chatId, turn: 1, type: "text", delta: "velho" }, 1002);
    expect(res.state).toBe(state);
  });

  test("marks denied turn with no text", () => {
    const initial = createInitialChatState("claude", 1000);
    const chatId = initial.activeChatId;
    let state = startChatTurn(initial, {
      chatId,
      turn: 1,
      text: "Apague tudo",
      context: {},
      attachments: [],
      now: 1001,
    });
    state = applyAgentEvent(
      state,
      { chatId, turn: 1, type: "tool", id: "t1", label: "Executando comando", status: "denied" },
      1002,
    ).state;
    const done = applyAgentEvent(
      state,
      { chatId, turn: 1, type: "done", sessionId: "s1", denied: true },
      1003,
    );
    const assistant = done.state.chats[0].messages[1];
    expect(assistant.denied).toBe(true);
    expect(assistant.text).toBe("");
    expect(done.finished).toEqual({ denied: true, hadError: false, hadText: false });
  });

  test("flags lost resumed session once when a resumed turn fails with session error", () => {
    const initial = createInitialChatState("claude", 1000);
    initial.chats[0].sessionId = "old-session";
    const chatId = initial.activeChatId;
    const started = startChatTurn(initial, {
      chatId,
      turn: 1,
      text: "Continue",
      context: {},
      attachments: [],
      usedSessionId: "old-session",
      now: 1001,
    });
    const res = applyAgentEvent(
      started,
      { chatId, turn: 1, type: "error", code: "failed", detail: "Session old-session not found" },
      1002,
    );
    expect(res.sessionLost).toBe(true);
    expect(isLostSessionError("failed", "No conversation found with session ID abc")).toBe(true);
    expect(isLostSessionError("signed_out", "session expired")).toBe(false);
  });

  test("attaches live job outputs to the active or latest assistant message", () => {
    const initial = createInitialChatState("claude", 1000);
    const chatId = initial.activeChatId;
    let state = startChatTurn(initial, {
      chatId,
      turn: 1,
      text: "Mescle",
      context: {},
      attachments: [],
      now: 1001,
    });
    state = attachChatOutputs(state, ["/tmp/final.pdf", "/tmp/final.pdf"]);
    expect(state.chats[0].messages[1].outputs).toEqual(["/tmp/final.pdf"]);
  });
});

describe("agent switch and conversation recap", () => {
  test("switching agent on non-empty chat starts a new session with a short recap", () => {
    const chat: ChatSession = {
      ...createChatSession("claude", 1000, "c1"),
      sessionId: "claude-sess-1",
      messages: [
        { id: "m1", role: "user", text: "Resuma o contrato", createdAt: 1001 },
        { id: "m2", role: "assistant", text: "O contrato tem prazo de 12 meses.", createdAt: 1002 },
      ],
    };
    const switched = switchChatAgent(chat, "codex", "Codex", 2000);
    expect(switched.agent).toBe("codex");
    expect(switched.sessionId).toBeNull();
    expect(switched.pendingRecap).toContain("Resuma o contrato");
    expect(switched.pendingRecap).toContain("12 meses");
    expect(switched.messages.at(-1)?.role).toBe("notice");
  });

  test("switching agent on empty chat does not add notice or recap", () => {
    const chat = createChatSession("claude", 1000, "c1");
    const switched = switchChatAgent(chat, "codex", "Codex", 2000);
    expect(switched.agent).toBe("codex");
    expect(switched.pendingRecap).toBeNull();
    expect(switched.messages).toHaveLength(0);
  });

  test("buildConversationRecap bounds long transcripts", () => {
    const messages: ChatMessage[] = Array.from({ length: 20 }, (_, i) => ({
      id: `m-${i}`,
      role: i % 2 === 0 ? "user" : "assistant",
      text: `Turno ${i}: ` + "texto ".repeat(80),
      createdAt: i,
    }));
    const recap = buildConversationRecap(messages, 600);
    expect(recap.length).toBeLessThanOrEqual(700);
    expect(recap).toContain("Turno 19");
  });
});

describe("suggestions, document path chips and streaming blocks", () => {
  test("always returns four suggestions tailored to open document or current tool", () => {
    const pdfSug = buildSuggestions("home", { kind: "pdf", path: "/docs/artigo.pdf", page: 2 });
    expect(pdfSug).toHaveLength(4);
    expect(pdfSug.some((s) => s.label.toLowerCase().includes("pdf") || s.prompt.toLowerCase().includes("pdf"))).toBe(true);

    const noteSug = buildSuggestions("tool:markdown-reader", { kind: "note", path: "/vault/nota.md" });
    expect(noteSug).toHaveLength(4);
    expect(noteSug.some((s) => s.prompt.toLowerCase().includes("nota"))).toBe(true);

    const mergeSug = buildSuggestions("tool:merge-pdf", null);
    expect(mergeSug).toHaveLength(4);
    const homeSug = buildSuggestions("home", null);
    expect(homeSug).toHaveLength(4);
  });

  test("extracts POSIX and Windows PDF and Markdown paths while ignoring URLs and unsafe paths", () => {
    const text = [
      "Criei `/home/ana/Docs/Relatório Final.pdf` e também /tmp/resumo.md.",
      "No Windows: `C:\\Users\\Ana\\Notas\\ideias.markdown` e D:/Papers/out.PDF.",
      "Não abrir https://example.com/fake.pdf nem /etc/passwd nem relativo/nota.md.",
    ].join("\n");
    const found = extractDocumentPaths(text);
    expect(found.map((f) => f.path)).toEqual([
      "/home/ana/Docs/Relatório Final.pdf",
      "/tmp/resumo.md",
      "C:\\Users\\Ana\\Notas\\ideias.markdown",
      "D:/Papers/out.PDF",
    ]);
    expect(found.map((f) => f.kind)).toEqual(["pdf", "note", "note", "pdf"]);
  });

  test("splits markdown into stable blocks without breaking fenced code blocks", () => {
    const md = "Primeiro parágrafo.\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```\n\nEscrevendo o final";
    const { stable, tail } = splitMarkdownBlocks(md);
    expect(stable).toEqual([
      "Primeiro parágrafo.",
      "```ts\nconst a = 1;\n\nconst b = 2;\n```",
    ]);
    expect(tail).toBe("Escrevendo o final");
  });

  test("resolves all six mascot states cleanly", () => {
    expect(
      resolveMascotState({
        chatOpen: false,
        running: false,
        activeToolRunning: false,
        hasError: false,
        hasActiveLiveJob: false,
        justFinishedOk: false,
      }),
    ).toBe("resting");
    expect(
      resolveMascotState({
        chatOpen: true,
        running: false,
        activeToolRunning: false,
        hasError: false,
        hasActiveLiveJob: false,
        justFinishedOk: false,
      }),
    ).toBe("listening");
    expect(
      resolveMascotState({
        chatOpen: true,
        running: true,
        activeToolRunning: false,
        hasError: false,
        hasActiveLiveJob: false,
        justFinishedOk: false,
      }),
    ).toBe("thinking");
    expect(
      resolveMascotState({
        chatOpen: true,
        running: true,
        activeToolRunning: true,
        hasError: false,
        hasActiveLiveJob: false,
        justFinishedOk: false,
      }),
    ).toBe("working");
    expect(
      resolveMascotState({
        chatOpen: false,
        running: false,
        activeToolRunning: false,
        hasError: true,
        hasActiveLiveJob: false,
        justFinishedOk: false,
      }),
    ).toBe("worried");
    expect(
      resolveMascotState({
        chatOpen: false,
        running: false,
        activeToolRunning: false,
        hasError: false,
        hasActiveLiveJob: false,
        justFinishedOk: true,
      }),
    ).toBe("happy");
  });
});

describe("turn lifecycle", () => {
  const begin = (sessionId: string | null = null, agent: "claude" | "agy" = "claude") => {
    const initial = createInitialChatState(agent, 1000);
    initial.chats[0].sessionId = sessionId;
    return startChatTurn(initial, {
      chatId: initial.activeChatId,
      turn: null,
      text: "Resuma",
      context: {},
      attachments: [],
      usedSessionId: sessionId,
      now: 1001,
    });
  };

  test("a turn is running before the backend numbers it, and ignores events until then", () => {
    const started = begin();
    const chatId = started.activeChatId;
    const event: AgentEvent = { chatId, turn: 4, type: "text", delta: "Oi" };
    expect(started.runningTurn?.turn).toBeNull();
    expect(applyAgentEvent(started, event).state).toBe(started);
    const confirmed = confirmTurn(started, started.runningTurn!.assistantMessageId, 4);
    expect(applyAgentEvent(confirmed, event).state.chats[0].messages.at(-1)?.text).toBe("Oi");
    expect(confirmTurn(started, "other", 4)).toBe(started);
  });

  test("a stopped first turn carries a recap to the next one", () => {
    const stopped = markRunningTurnStopped(begin());
    expect(stopped.chats[0].messages.at(-1)?.stopped).toBe(true);
    expect(recapForNextTurn(stopped.chats[0])).toContain("Resuma");
    expect(recapForNextTurn({ ...stopped.chats[0], sessionId: "s" })).toBe("");
  });

  test("a message that failed without an answer is not repeated in the recap", () => {
    const started = begin();
    const running = started.runningTurn!;
    const failed = applyAgentEvent(confirmTurn(started, running.assistantMessageId, 1), {
      chatId: running.chatId,
      turn: 1,
      type: "error",
      code: "signed_out",
      detail: "",
    }).state;
    expect(failed.chats[0].messages.at(-1)?.agent).toBe("claude");
    expect(recapForNextTurn(failed.chats[0])).toBe("");
  });

  test("says so when Antigravity silently answered in a new session", () => {
    const finish = (sessionId: string) => {
      const started = begin("old", "agy");
      const running = started.runningTurn!;
      return applyAgentEvent(confirmTurn(started, running.assistantMessageId, 1), {
        chatId: running.chatId,
        turn: 1,
        type: "done",
        sessionId,
        denied: false,
      }).state.chats[0];
    };
    expect(finish("old").messages.at(-1)?.role).toBe("assistant");
    expect(finish("new").messages.at(-1)?.role).toBe("notice");
    expect(finish("new").sessionId).toBe("new");
  });

  test("the lost-session notice sits above the answer it explains", () => {
    const started = begin("old");
    const running = started.runningTurn!;
    const retried = startChatTurn(started, {
      chatId: running.chatId,
      turn: null,
      text: "Resuma",
      context: {},
      attachments: [],
      retriedLostSession: true,
      reuseAssistantMessageId: running.assistantMessageId,
      noticeText: "Continuei em outra.",
    });
    expect(retried.chats[0].messages.map((m) => m.role)).toEqual(["user", "notice", "assistant"]);
  });

  test("new chat reuses the blank one instead of pushing real chats out", () => {
    const once = openNewChat(createInitialChatState("claude", 1000), "codex", 2000);
    expect(once.chats).toHaveLength(1);
    expect(once.chats[0].agent).toBe("codex");
    const talked = markRunningTurnStopped(begin());
    const next = openNewChat(talked, "claude", 3000);
    expect(next.chats).toHaveLength(2);
    expect(openNewChat(next, "claude", 4000).chats).toHaveLength(2);
  });
});

test("asks for a file only when a suggestion needs one and none is open", () => {
  expect(buildSuggestions("home", null).some((s) => s.needsFile)).toBe(true);
  expect(buildSuggestions("home", { kind: "pdf", path: "/a.pdf" }).some((s) => s.needsFile)).toBe(false);
});

test("a path shown inside the text is not repeated below it", () => {
  expect(isInlineChip("Salvei em `/n/A.md`.", "/n/A.md")).toBe(true);
  expect(isInlineChip("[nota](/n/A.md)", "/n/A.md")).toBe(true);
  expect(isInlineChip("Salvei em /n/A.md", "/n/A.md")).toBe(false);
});

describe("continuing an answer a rule got", () => {
  const answer = {
    agent: "codex" as const,
    sessionId: "s-1",
    question: "Resuma cada nota",
    answer: "x".repeat(2_000),
    files: ["/a.md"],
    outputs: ["/b.md"],
  };

  test("goes on in the agent's own session, beside the other chats", () => {
    const before = createInitialChatState("claude", 1);
    const used = { ...before, chats: [{ ...before.chats[0], messages: [{ id: "m", role: "user" as const, text: "oi", createdAt: 1 }] }] };
    const next = openChatFromAnswer(used, answer, 2);
    expect(next.chats).toHaveLength(2);
    const chat = next.chats.find((c) => c.id === next.activeChatId)!;
    expect(chat).toMatchObject({ agent: "codex", sessionId: "s-1", title: "Resuma cada nota" });
    expect(chat.messages.map((m) => m.role)).toEqual(["user", "assistant"]);
    expect(recapForNextTurn(chat)).toBe("");
  });

  test("tells the whole answer when there is no session to go on with", () => {
    const next = openChatFromAnswer(createInitialChatState("claude", 1), { ...answer, sessionId: null }, 2);
    expect(next.chats).toHaveLength(1);
    expect(recapForNextTurn(next.chats[0])).toContain(answer.answer);
  });
});
