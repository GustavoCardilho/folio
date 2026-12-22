import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export const AGENT_EVENT = "agent-event";

export type AgentId = "claude" | "codex" | "agy";

export type AgentState =
  | "ready"
  | "not_installed"
  | "signed_out"
  | "unknown"
  | "unsupported";

export interface AgentInfo {
  id: AgentId;
  name: string;
  state: AgentState;
  version: string | null;
  path: string | null;
  loginCommand: string;
  installHint: string;
  reason: string | null;
}

export interface OpenDocumentContext {
  kind: "pdf" | "note";
  path: string;
  page?: number;
}

export interface TriggerContext {
  tool?: string | null;
  outcome?: string | null;
  files?: string[];
  destination?: string | null;
}

export interface AgentContext {
  openDocument?: OpenDocumentContext | null;
  currentTool?: string | null;
  destination?: string | null;
  trigger?: TriggerContext | null;
}

export interface AgentSendRequest {
  chatId: string;
  agent: AgentId;
  text: string;
  context?: AgentContext;
  attachments?: string[];
  sessionId?: string | null;
  model?: string | null;
}

export type ToolStatus = "running" | "done" | "failed" | "denied";

export type AgentErrorCode =
  | "signed_out"
  | "not_installed"
  | "limit"
  | "model"
  | "failed";

export type AgentEvent = { chatId: string; turn: number } & (
  | { type: "text"; delta: string }
  | { type: "tool"; id: string; label: string; status: ToolStatus }
  /** `denied`: a refused action ended the turn without an answer after it. */
  | { type: "done"; sessionId: string | null; denied: boolean }
  | { type: "error"; code: AgentErrorCode; detail: string }
);

/** Detect installed CLI agents, their versions, and sign-in status. */
export async function agentList(refresh = false): Promise<AgentInfo[]> {
  return invoke<AgentInfo[]>("agent_list", { refresh });
}

/** Start one agent turn and return its turn number. Events arrive on `agent-event`. */
export async function agentSend(request: AgentSendRequest): Promise<number> {
  return invoke<number>("agent_send", { request });
}

/** Stop the active turn for `chatId`, killing its process tree. */
export async function agentStop(chatId: string): Promise<boolean> {
  return invoke<boolean>("agent_stop", { chatId });
}

/** Subscribe to streaming `agent-event` payloads from the backend. */
export async function onAgentEvent(
  handler: (event: AgentEvent) => void,
): Promise<UnlistenFn> {
  return listen<AgentEvent>(AGENT_EVENT, (ev) => {
    handler(ev.payload);
  });
}
