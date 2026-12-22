import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { AgentId } from "@/folio/agent-api";

export const FLOW_EVENT = "flow-event";

// --- Flows ---

export type ItemKind = "pdf" | "note" | "text";
export type ErrorPolicy = "stop" | "continue" | "branch";

export interface FlowNode {
  id: string;
  kind: string;
  name?: string;
  params: Record<string, unknown>;
  position: { x: number; y: number };
  onError: ErrorPolicy;
  retries: number;
  /** "Guardar também": its results are saved even when other steps follow. */
  keep: boolean;
}

export interface FlowEdge {
  from: string;
  output: string;
  to: string;
}

export interface Flow {
  v: 1;
  /** Empty for a flow that was not saved yet. */
  id: string;
  name: string;
  /** Only `flowEnable` changes it. */
  enabled: boolean;
  createdBy: "user" | "chat";
  outputFolder?: string;
  maxAiCalls?: number;
  nodes: FlowNode[];
  edges: FlowEdge[];
}

/** `code` is a `ProblemCode` of `folio-flow` in snake_case, e.g. `missing_trigger`. */
export interface FlowProblem {
  code: string;
  nodeId?: string;
  field?: string;
  detail?: string;
}

// --- Catalogue ---

export type ParamKind =
  | "string"
  | "multiline"
  | "path"
  | "filename"
  | "subfolder"
  | "integer"
  | "number"
  | "boolean"
  | "enum"
  | "string_list"
  | "choice_list"
  | "page_ranges"
  | "color"
  | "time_hm";

export interface ParamSpec {
  name: string;
  kind: ParamKind;
  required: boolean;
  default: unknown;
  supportsTemplates: boolean;
  min?: number;
  max?: number;
  maxLength?: number;
  enumValues?: string[];
  visibleWhen?: { param: string; equals: string };
}

export type OutputProduces = { kind: "fixed"; types: ItemKind[] } | { kind: "pass_through" };

export type OutputSchema =
  | { mode: "fixed"; ports: { id: string; produces: OutputProduces }[] }
  /** One output for each `{ id, label }` in `param`, plus `fallback_id`. */
  | { mode: "dynamic_choices"; param: string; fallback_id: string; produces: OutputProduces };

export interface StepSpec {
  kind: string;
  group: "trigger" | "pdf" | "ai" | "logic" | "output";
  batchMode: "none" | "per_item" | "all_items" | "configurable";
  isAi: boolean;
  canPause: boolean;
  requiresPassword?: PasswordKind;
  input: { accepts: ItemKind[] };
  outputs: OutputSchema;
  params: ParamSpec[];
}

export interface FlowCatalogue {
  steps: StepSpec[];
  /** Names that go between `{{` and `}}`, besides `step.<id>`. */
  variables: string[];
}

export interface FlowTemplate {
  slug: string;
  flow: Flow;
}

// --- Runs ---

export type RunStatus =
  | "running"
  | "paused"
  | "succeeded"
  | "failed"
  | "cancelled"
  | "limit_reached"
  | "interrupted";

export type StepStatus =
  | "waiting"
  | "running"
  | "done"
  | "skipped"
  | "failed"
  | "needs_approval"
  | "needs_password"
  | "cancelled";

export type PasswordKind = "unlock" | "protect";
export type DisabledReason = "too_many_runs" | "failures" | "invalid";

export interface ItemSummary {
  name: string;
  kind: ItemKind;
  /** While a run goes on it may be in a temporary folder that goes away. */
  file?: string;
  textPreview?: string;
  source: string;
}

export interface StepRecord {
  nodeId: string;
  status: StepStatus;
  inputs: ItemSummary[];
  outputs: Record<string, ItemSummary[]>;
  responsePreview?: string;
  errorCount: number;
  /** `code` or `code: detail`, in English; file errors begin with `file access error: `, AI ones with `AI error: `. */
  error?: string;
  retriesUsed: number;
}

export interface RunTrigger {
  kind: "event" | "folder" | "daily" | "manual" | "test";
  tool?: string;
  outcome?: string;
  files: string[];
}

export interface FlowRun {
  runId: string;
  flowId: string;
  /** `automation`: its trigger fired. */
  origin: "app" | "cli" | "chat" | "automation";
  status: RunStatus;
  startedAtMs: number;
  finishedAtMs?: number;
  aiCalls: number;
  steps: Record<string, StepRecord>;
  savedFiles: string[];
  error?: string;
  trigger: RunTrigger;
  /** Last answer of each AI step, by step id. `sessionId` goes on in the chat. */
  answers: Record<string, { agent: AgentId; sessionId?: string; text: string }>;
}

export interface FlowDetails {
  flow: Flow;
  problems: FlowProblem[];
  /** Set when Folio turned the flow off by itself. */
  disabledReason: DisabledReason | null;
  lastRun: {
    runId: string;
    status: RunStatus;
    startedAtMs: number;
    finishedAtMs: number | null;
    error: string | null;
    savedFiles: string[];
  } | null;
}

/** What a run asks the user. Its fields come from the engine in snake_case. */
export type PauseRequest = { pause_id: string; run_id: string; node_id: string } & (
  | { kind: "approval"; message: string; items: ItemSummary[] }
  | { kind: "password"; password_kind: PasswordKind; file: string | null }
);

export interface WaitingRun {
  flowId: string;
  flowName: string;
  test: boolean;
  request: PauseRequest;
}

export type FlowAnswer =
  | { kind: "approval"; approved: boolean }
  /** `null`: the user does not want to give it. */
  | { kind: "password"; password: string | null };

// --- Events ---

type StepEvent = { run_id: string; node_id: string };

export type FlowEvent =
  | { type: "run_queued"; run_id: string; flow_id: string; name: string; trigger: RunTrigger; test: boolean }
  /** It left the line without starting. */
  | { type: "run_dropped"; run_id: string; flow_id: string }
  /** `folio-pdf workflow run` asked for it and it was not accepted. */
  | { type: "run_refused"; flow_id: string; code: string }
  | { type: "run_started"; run_id: string; flow_id: string; at_ms: number }
  | {
      type: "run_finished";
      run_id: string;
      flow_id: string;
      status: RunStatus;
      at_ms: number;
      saved_files: string[];
      error: string | null;
    }
  | ({ type: "step_waiting" } & StepEvent)
  | ({ type: "step_running"; done: number; total: number } & StepEvent)
  | ({ type: "step_needs_approval"; pause_id: string; message: string; items: ItemSummary[] } & StepEvent)
  | ({
      type: "step_needs_password";
      pause_id: string;
      password_kind: PasswordKind;
      file: string | null;
    } & StepEvent)
  | ({
      type: "step_done";
      inputs: ItemSummary[];
      outputs: Record<string, ItemSummary[]>;
      error_count: number;
      /** Results already saved: temporary file -> where it was saved. */
      saved?: Record<string, string>;
    } & StepEvent)
  | ({ type: "step_skipped" } & StepEvent)
  | ({ type: "step_failed"; error: string } & StepEvent)
  /** `own`: this window made the change. */
  | {
      type: "flows_changed";
      flow_id: string | null;
      change: "added" | "saved" | "enabled" | "disabled" | "removed" | null;
      created_by: "user" | "chat" | null;
      own: boolean;
    }
  | { type: "flow_disabled"; flow_id: string; name: string; reason: DisabledReason }
  | {
      type: "notify";
      run_id: string;
      flow_id: string;
      node_id: string;
      message: string;
      tone: "info" | "success" | "celebrate" | "warning";
    }
  | { type: "open_panel"; run_id: string; node_id: string; path: string; page: number | null };

/**
 * Rejection of every command below. Codes: `not_found`, `invalid_args`,
 * `invalid_flow` (with `problems`), `busy`, `io_error`, `invalid_store`,
 * `other_window` (another open Folio runs the flows), `needs_files`,
 * `invalid_file`, `too_many_files`, `not_waiting`, `password_too_short`,
 * `wrong_answer`, `unavailable`, `internal`.
 */
export interface FlowCommandError {
  code: string;
  detail: string | null;
  problems?: FlowProblem[];
}

// --- Commands ---

export async function flowCatalogue(): Promise<FlowCatalogue> {
  return invoke<FlowCatalogue>("flow_catalogue");
}

/** Ready-made flows with an empty id: saving one makes a new flow. */
export async function flowTemplates(): Promise<FlowTemplate[]> {
  return invoke<FlowTemplate[]>("flow_templates");
}

export async function flowList(): Promise<FlowDetails[]> {
  return invoke<FlowDetails[]>("flow_list");
}

export async function flowGet(id: string): Promise<FlowDetails> {
  return invoke<FlowDetails>("flow_get", { id });
}

/** Save a flow (a new one when its id is empty). One that is on and became invalid is turned off. */
export async function flowSave(flow: Flow): Promise<FlowDetails> {
  return invoke<FlowDetails>("flow_save", { flow });
}

/** Remove a flow and its history, stopping its runs. */
export async function flowRemove(id: string): Promise<void> {
  return invoke<void>("flow_remove", { id });
}

export async function flowEnable(id: string, enabled: boolean): Promise<FlowDetails> {
  return invoke<FlowDetails>("flow_enable", { id, enabled });
}

export async function flowValidate(flow: Flow): Promise<FlowProblem[]> {
  return invoke<FlowProblem[]>("flow_validate", { flow });
}

/** Put a run in line and return its id. */
export async function flowRun(id: string, files: string[] = []): Promise<string> {
  return invoke<string>("flow_run", { id, files });
}

/** Run the saved flow with its results in a temporary folder, and no history. */
export async function flowTest(
  id: string,
  files: string[] = [],
): Promise<{ runId: string; folder: string }> {
  return invoke<{ runId: string; folder: string }>("flow_test", { id, files });
}

export async function flowOpenTestFolder(folder: string): Promise<void> {
  return invoke<void>("flow_open_test_folder", { folder });
}

/** Stop a run, or take it out of the line. */
export async function flowCancel(runId: string): Promise<boolean> {
  return invoke<boolean>("flow_cancel", { runId });
}

/** Answer a run that waits. The only way a password goes to a flow: never store it. */
export async function flowAnswer(runId: string, pauseId: string, answer: FlowAnswer): Promise<void> {
  return invoke<void>("flow_answer", { runId, pauseId, answer });
}

/** Runs waiting for the user, oldest first. */
export async function flowWaiting(): Promise<WaitingRun[]> {
  return invoke<WaitingRun[]>("flow_waiting");
}

/** The last 20 runs of a flow, newest first, with those going on. */
export async function flowRuns(id: string): Promise<FlowRun[]> {
  return invoke<FlowRun[]>("flow_runs", { id });
}

/** The agent of AI steps set to "default". Call it at start and when it changes. */
export async function flowSetDefaultAgent(agent: AgentId | null): Promise<void> {
  return invoke<void>("flow_set_default_agent", { agent });
}

export async function onFlowEvent(handler: (event: FlowEvent) => void): Promise<UnlistenFn> {
  return listen<FlowEvent>(FLOW_EVENT, (ev) => {
    handler(ev.payload);
  });
}
