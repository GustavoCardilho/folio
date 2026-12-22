/**
 * The JSON contract of `crates/folio-flow`, as the app sees it. The step
 * catalogue itself is never copied here: it comes from the backend.
 */

export type ItemKind = "pdf" | "note" | "text";
export type StepGroup = "trigger" | "pdf" | "ai" | "logic" | "output";
export type ErrorPolicy = "stop" | "continue" | "branch";

export const MAIN_OUTPUT = "main";
export const ERROR_OUTPUT = "error";
export const MAX_NODES = 100;
export const MAX_NAME_BYTES = 200;
export const MAX_RETRIES = 3;
export const DEFAULT_MAX_AI_CALLS = 50;
export const MAX_AI_CALLS_CAP = 500;
export const MIN_PROTECT_PASSWORD_LEN = 4;

export type ParamValue = string | number | boolean | null | string[] | Choice[];
export type Params = Record<string, ParamValue>;

export interface Choice {
  id: string;
  label: string;
}

export interface Position {
  x: number;
  y: number;
}

export interface FlowNode {
  id: string;
  kind: string;
  name?: string;
  params: Params;
  position: Position;
  onError: ErrorPolicy;
  retries: number;
  keep: boolean;
}

export interface FlowEdge {
  from: string;
  output: string;
  to: string;
}

export interface Flow {
  v: number;
  id: string;
  name: string;
  enabled: boolean;
  createdBy: "user" | "chat";
  outputFolder?: string;
  maxAiCalls?: number;
  nodes: FlowNode[];
  edges: FlowEdge[];
}

export interface FlowTemplate {
  slug: string;
  flow: Flow;
}

// --- Catalogue ---

export type ParamType =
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
  kind: ParamType;
  required: boolean;
  default: ParamValue;
  supportsTemplates: boolean;
  min?: number;
  max?: number;
  maxLength?: number;
  enumValues?: string[];
  visibleWhen?: { param: string; equals: string };
}

export type OutputKind = { kind: "fixed"; types: ItemKind[] } | { kind: "pass_through" };

export type OutputSchema =
  | { mode: "fixed"; ports: { id: string; produces: OutputKind }[] }
  // The fields of enum variants keep Rust's own spelling.
  | { mode: "dynamic_choices"; param: string; fallback_id: string; produces: OutputKind };

export type PasswordKind = "unlock" | "protect";

export interface StepSpec {
  kind: string;
  group: StepGroup;
  batchMode: "none" | "per_item" | "all_items" | "configurable";
  isAi: boolean;
  canPause: boolean;
  requiresPassword?: PasswordKind;
  input: { accepts: ItemKind[] };
  outputs: OutputSchema;
  params: ParamSpec[];
}

export interface ValidationProblem {
  code: string;
  nodeId?: string;
  field?: string;
  detail?: string;
}

// --- Runs ---

export interface ItemSummary {
  name: string;
  kind: ItemKind;
  file?: string;
  textPreview?: string;
  source: string;
}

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

export interface StepRecord {
  nodeId: string;
  status: StepStatus;
  inputs: ItemSummary[];
  outputs: Record<string, ItemSummary[]>;
  responsePreview?: string;
  errorCount: number;
  error?: string;
  retriesUsed: number;
}

export interface RunRecord {
  runId: string;
  flowId: string;
  origin: "app" | "cli" | "chat" | "automation";
  status: RunStatus;
  startedAtMs: number;
  finishedAtMs?: number;
  aiCalls: number;
  steps: Record<string, StepRecord>;
  savedFiles: string[];
  error?: string;
}

/** Live events. Their fields are spelled as Rust sends them. */
export type FlowEvent =
  | { type: "run_started"; run_id: string; flow_id: string; at_ms: number }
  | { type: "step_waiting"; run_id: string; node_id: string }
  | { type: "step_running"; run_id: string; node_id: string; done: number; total: number }
  | {
      type: "step_needs_approval";
      run_id: string;
      node_id: string;
      pause_id: string;
      message: string;
      items: ItemSummary[];
    }
  | {
      type: "step_needs_password";
      run_id: string;
      node_id: string;
      pause_id: string;
      password_kind: PasswordKind;
      file: string | null;
    }
  | {
      type: "step_done";
      run_id: string;
      node_id: string;
      inputs: ItemSummary[];
      outputs: Record<string, ItemSummary[]>;
      error_count: number;
    }
  | { type: "step_skipped"; run_id: string; node_id: string }
  | { type: "step_failed"; run_id: string; node_id: string; error: string }
  | {
      type: "run_finished";
      run_id: string;
      flow_id: string;
      status: RunStatus;
      at_ms: number;
      saved_files: string[];
      error: string | null;
    };

/** A step waiting for the user. Never carries a password. */
export type Pause = {
  pauseId: string;
  runId: string;
  flowId: string;
  nodeId: string;
} & (
  | { kind: "approval"; message: string; items: ItemSummary[] }
  | { kind: "password"; passwordKind: PasswordKind; file: string | null }
);
